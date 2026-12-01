// The client's copy of the world: entities as the protocol sends them, the vocabulary from `welcome`, the
// clock, and what signals have shown about each entity.

export class World {
  constructor() {
    this.ents = new Map();
    this.names = new Map();
    this.actions = new Map();
    this.mods = [];
    this.now = 0;
    this.nowIso = '';
    this.player = null;
    /** Per entity: the latest of each kind of thing it was seen doing, from signals (omniscient). */
    this.seen = new Map();
    /** What the player perceives of things, by id (`base::perceive`). */
    this.percepts = new Map();
  }

  welcome(msg) {
    for (const n of msg.names) this.names.set(n.name, n.kind);
    this.kinds = msg.kinds || {};
    for (const a of msg.actions) this.actions.set(a.id, a);
    this.mods = msg.mods;
    this.setTime(msg.time);
  }

  setTime(t) {
    this.now = t.ms;
    this.nowIso = t.iso;
  }

  put(e) {
    this.ents.set(e.id, e);
    return e;
  }

  get(id) {
    return this.ents.get(id);
  }

  forget(id) {
    this.ents.delete(id);
  }

  has(e, name) {
    return !!e && Object.prototype.hasOwnProperty.call(e.components, name);
  }

  comp(e, name) {
    return e ? e.components[name] : undefined;
  }

  /** Targets of relation `rel` from `e`. */
  rel(e, rel) {
    return e ? e.relations.filter(([n]) => n === rel).map(([, t]) => t) : [];
  }

  container(e) {
    return this.rel(e, 'base:In')[0];
  }

  /** The innermost place containing `e`, among entities this client has. */
  placeOf(e) {
    let cur = e;
    for (let i = 0; cur && i < 64; i++) {
      if (this.has(cur, 'base:Place')) return cur.id;
      cur = this.get(this.container(cur));
    }
    return undefined;
  }

  isPerson(e) {
    return this.has(e, 'base:Person');
  }

  /** How the player names something: as they perceive it when they do, else by its own name. */
  name(idOrEnt) {
    const id = typeof idOrEnt === "object" ? idOrEnt.id : idOrEnt;
    const p = this.rawNames ? undefined : this.percepts.get(id);
    if (p) return plainText(p.name);
    const e = typeof idOrEnt === "object" ? idOrEnt : this.get(idOrEnt);
    if (!e) return "something";
    const pn = this.comp(e, 'base:PersonName');
    if (pn) return pn.family ? `${pn.given} ${pn.family}` : pn.given;
    const n = this.comp(e, 'base:Name');
    if (n) return n.text;
    if (e.def) return defLabel(e.def);
    const part = this.partKey(e);
    if (part) return part;
    return "something";
  }

  /** A body part's key in its owner's plan (`left hand`), if the owner and plan are known. */
  partKey(e) {
    const bp = this.comp(e, 'base:BodyPart');
    if (!bp) return undefined;
    const body = this.comp(this.get(bp.owner), 'base:Body');
    const plan = body && this.comp(this.get(body.plan), 'base:BodyPlan');
    const key = plan && plan.parts[bp.index] && plan.parts[bp.index].key;
    return key ? key.replace(/_/g, ' ') : undefined;
  }

  givenName(e) {
    const pn = this.comp(e, 'base:PersonName');
    return pn ? pn.given : this.name(e);
  }

  ageYears(e) {
    const b = this.comp(e, 'base:Born');
    if (!b) return undefined;
    const born = new Date(b.at);
    const now = new Date(this.now);
    let y = now.getUTCFullYear() - born.getUTCFullYear();
    if (
      now.getUTCMonth() < born.getUTCMonth() ||
      (now.getUTCMonth() === born.getUTCMonth() && now.getUTCDate() < born.getUTCDate())
    )
      y--;
    return y;
  }

  /** Records a signal against the entities it is about. */
  signal(name, data, timeMs) {
    const note = (id, kind) => {
      if (id === undefined || id === null) return;
      let s = this.seen.get(id);
      if (!s) this.seen.set(id, (s = {}));
      s[kind] = { name, data, at: timeMs };
    };
    switch (name) {
      case 'base:Uttered':
        note(data.speaker, 'said');
        for (const t of data.to || []) note(t, 'heard');
        break;
      case 'base:ActionStarted':
      case 'base:ActionCompleted':
      case 'base:ActionFailed':
      case 'base:ActionInterrupted':
        note(data.actor, 'action');
        break;
      case 'base:Moved':
        note(data.who, 'moved');
        break;
    }
  }
}

/** A readable label for a def id: `social:act/greet` → `greet`, `town:place/park` → `park`. */
export function defLabel(def) {
  const local = def.includes(':') ? def.slice(def.indexOf(':') + 1) : def;
  const last = local.includes('/') ? local.slice(local.lastIndexOf('/') + 1) : local;
  return last.replace(/_/g, ' ');
}

/** `needs:eat` → `eat`. */
export function actionLabel(id) {
  return defLabel(id);
}

export function isLevel(v) {
  return (
    v && typeof v === 'object' && 'value' in v && 'per_hour' in v && 'at' in v && 'min' in v && 'max' in v
  );
}

/** The value of a `base` Level at `t` (ms), as the server computes it. */
export function levelAt(l, t) {
  const hours = (t - l.at) / 3_600_000;
  return Math.min(l.max, Math.max(l.min, l.value + l.per_hour * hours));
}

function plainText(r) {
  if (r === null || r === undefined) return '';
  if (typeof r === 'string') return r;
  if (Array.isArray(r)) return r.map(plainText).join('');
  return `${r.text || ''}${(r.of || []).map(plainText).join('')}`;
}
