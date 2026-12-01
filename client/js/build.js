// Structured param values: records, one-ofs, lists, refs and named kinds, as action forms describe them.
//
// A value under construction is plain JSON with two differences: a hole is `undefined`, and an entity is
// `{ $ent: id }` until the request is built, when it becomes its index in the request's refs.

import { esc } from './present.js';
import { defLabel } from './world.js';

export const STRUCTURED = new Set(['record', 'one_of', 'list', 'named', 'ref']);

export function resolve(world, kind) {
  let k = kind;
  for (let i = 0; k && k.kind === 'named' && i < 16; i++) k = world.kinds[k.name];
  return k || { kind: 'text' };
}

/** The value a fresh slot of `kind` starts with: containers start empty, anything else is a hole. */
export function initial(world, kind) {
  const k = resolve(world, kind);
  if (k.kind === 'record') return {};
  if (k.kind === 'list') return [];
  return undefined;
}

function isEnt(v) {
  return v && typeof v === 'object' && '$ent' in v;
}

/** Required positions still unfilled, depth first: `[{ path, kind, key }]`. */
export function holes(world, kind, value, path = [], key = '') {
  const k = resolve(world, kind);
  if (value === undefined) return [{ path, kind: k, key }];
  const out = [];
  if (k.kind === 'record') {
    for (const f of k.fields) {
      const v = value[f.key];
      if (v === undefined) {
        if (!f.optional) out.push(...holes(world, f, undefined, [...path, f.key], f.key));
      } else out.push(...holes(world, f, v, [...path, f.key], f.key));
    }
  } else if (k.kind === 'one_of') {
    const tag = Object.keys(value)[0];
    const variant = k.variants.find((v) => v.key === tag);
    if (variant) out.push(...holes(world, variant, value[tag], [...path, tag], tag));
  } else if (k.kind === 'list') {
    value.forEach((v, i) => out.push(...holes(world, k.item, v, [...path, i], key)));
  }
  return out;
}

export function getAt(value, path) {
  let v = value;
  for (const p of path) {
    if (v === undefined || v === null) return undefined;
    v = v[p];
  }
  return v;
}

/** `value` with `path` set to `v` (undefined unsets it). Copies along the path. */
export function setAt(value, path, v) {
  if (path.length === 0) return v;
  const [head, ...rest] = path;
  const copy = Array.isArray(value) ? [...value] : { ...(value || {}) };
  const next = setAt(copy[head], rest, v);
  if (next === undefined && !Array.isArray(copy)) delete copy[head];
  else copy[head] = next;
  return copy;
}

/** The kind at `path` inside a value of `kind`. */
export function kindAt(world, kind, value, path) {
  let k = resolve(world, kind);
  let v = value;
  for (const p of path) {
    if (k.kind === 'record') k = resolve(world, k.fields.find((f) => f.key === p) || { kind: 'text' });
    else if (k.kind === 'one_of') k = resolve(world, k.variants.find((x) => x.key === p) || { kind: 'text' });
    else if (k.kind === 'list') k = resolve(world, k.item);
    v = v === undefined ? undefined : v[p];
  }
  return k;
}

/**
 * Candidates for the position `path`, whose kind is `k`. `leaf(kind, q)` gives candidates for leaf kinds
 * (entities, defs, numbers, words) as `{ value, label, note? }`; this adds structure: a one-of offers its
 * variants' leaves directly (typing a name fills a term with that person), and its structured variants by
 * name; a record offers its optional fields not yet set; a list offers new items.
 */
export function candidates(world, k, value, path, q, leaf) {
  const out = [];
  if (k.kind === 'one_of') {
    for (const variant of k.variants) {
      const vk = resolve(world, variant);
      if (STRUCTURED.has(vk.kind) && vk.kind !== 'ref') {
        out.push({ set: { path, value: { [variant.key]: initial(world, variant) } }, label: variant.key, note: 'structure' });
      } else {
        for (const c of leaf(vk, q)) out.push({ ...c, set: { path, value: { [variant.key]: c.value } }, note: variant.key + (c.note ? ` · ${c.note}` : '') });
      }
    }
    return out;
  }
  if (k.kind === 'record') {
    const here = getAt(value, path) || {};
    for (const f of k.fields) {
      if (here[f.key] === undefined) out.push({ set: { path: [...path, f.key], value: initial(world, f), open: true }, label: `+ ${f.key}`, note: f.optional ? 'optional' : '' });
    }
    return out;
  }
  if (k.kind === 'list') {
    const list = getAt(value, path) || [];
    const ik = resolve(world, k.item);
    if (STRUCTURED.has(ik.kind) && ik.kind !== 'ref') {
      out.push({ set: { path: [...path, list.length], value: initial(world, k.item), open: true }, label: '+ item' });
    } else {
      for (const c of leaf(ik, q)) out.push({ ...c, set: { path: [...path, list.length], value: c.value } });
    }
    return out;
  }
  return leaf(k, q).map((c) => ({ ...c, set: { path, value: c.value } }));
}

/** The value as it goes on the wire: entities become indexes into `refs`, which grows as needed. */
export function toWire(world, kind, value, refs) {
  const k = resolve(world, kind);
  if (value === undefined) return undefined;
  if (isEnt(value)) {
    let i = refs.indexOf(value.$ent);
    if (i < 0) i = refs.push(value.$ent) - 1;
    return i;
  }
  if (k.kind === 'record') {
    const o = {};
    for (const f of k.fields) {
      const v = toWire(world, f, value[f.key], refs);
      if (v !== undefined) o[f.key] = v;
    }
    return o;
  }
  if (k.kind === 'one_of') {
    const tag = Object.keys(value)[0];
    const variant = k.variants.find((v) => v.key === tag);
    return { [tag]: variant ? toWire(world, variant, value[tag], refs) : value[tag] };
  }
  if (k.kind === 'list') return value.map((v) => toWire(world, k.item, v, refs));
  return value;
}

/** The inverse of `toWire`, for loading a request (a suggestion, something to answer). */
export function fromWire(world, kind, value, refs) {
  const k = resolve(world, kind);
  if (value === undefined || value === null) return undefined;
  if (k.kind === 'ref') return typeof value === 'number' && refs[value] !== undefined ? { $ent: refs[value] } : value;
  if (k.kind === 'record' && typeof value === 'object') {
    const o = {};
    for (const f of k.fields) if (value[f.key] !== undefined) o[f.key] = fromWire(world, f, value[f.key], refs);
    return o;
  }
  if (k.kind === 'one_of' && typeof value === 'object') {
    const tag = Object.keys(value)[0];
    const variant = k.variants.find((v) => v.key === tag);
    return { [tag]: variant ? fromWire(world, variant, value[tag], refs) : value[tag] };
  }
  if (k.kind === 'list' && Array.isArray(value)) return value.map((v) => fromWire(world, k.item, v, refs));
  return value;
}

/**
 * The value as compact HTML: records as `key value` runs, one-ofs as their value marked with the variant,
 * holes as `?key`. Every position is clickable (`data-c="node"`), so any part can be re-chosen.
 */
export function render(world, kind, value, path, slot, cursor, labelOf) {
  const k = resolve(world, kind);
  const at = JSON.stringify(path);
  const cur = cursor && JSON.stringify(cursor) === at ? ' cur' : '';
  const node = (inner, cls = '') =>
    `<span class="bn ${cls}${cur}" data-c="node" data-i="${slot}" data-path="${esc(at)}">${inner}</span>`;
  if (value === undefined) return node("?", "hole");
  if (isEnt(value)) return node(esc(world.name(value.$ent)), 'ent');
  if (k.kind === 'record') {
    const parts = k.fields
      .filter((f) => value[f.key] !== undefined || !f.optional)
      .map((f) => `<span class="bk">${esc(f.key)}</span> ${render(world, f, value[f.key], [...path, f.key], slot, cursor, labelOf)}`);
    return node(`(${parts.join(' ')})`, 'rec');
  }
  if (k.kind === 'one_of') {
    const tag = Object.keys(value)[0];
    const variant = k.variants.find((v) => v.key === tag) || { kind: 'text' };
    return node(`<span class="bt">${esc(tag)}</span>${render(world, variant, value[tag], [...path, tag], slot, cursor, labelOf)}`, 'one');
  }
  if (k.kind === 'list') {
    return node(`[${value.map((v, i) => render(world, k.item, v, [...path, i], slot, cursor, labelOf)).join(', ')}]`, 'list');
  }
  if (k.kind === 'def' && typeof value === 'string') return node(esc(defLabel(value)), 'leaf');
  if (k.kind === 'flag') return node(value ? 'yes' : 'no', 'leaf');
  return node(esc(labelOf ? labelOf(k, value) : typeof value === 'string' ? value : JSON.stringify(value)), 'leaf');
}

/** The value as plain text, in the same shape as `render`. */
export function text(world, kind, value, labelOf) {
  const k = resolve(world, kind);
  if (value === undefined) return '?';
  if (isEnt(value)) return world.name(value.$ent);
  if (k.kind === 'record')
    return `(${k.fields
      .filter((f) => value[f.key] !== undefined)
      .map((f) => `${f.key} ${text(world, f, value[f.key], labelOf)}`)
      .join(' ')})`;
  if (k.kind === 'one_of') {
    const tag = Object.keys(value)[0];
    return `${tag} ${text(world, k.variants.find((v) => v.key === tag) || { kind: 'text' }, value[tag], labelOf)}`;
  }
  if (k.kind === 'list') return `[${value.map((v) => text(world, k.item, v, labelOf)).join(', ')}]`;
  if (k.kind === 'def' && typeof value === 'string') return defLabel(value);
  return labelOf ? labelOf(k, value) : typeof value === 'string' ? value : JSON.stringify(value);
}

/** Entities a value under construction names (its `ref` positions). */
export function entsIn(value, out = new Set()) {
  if (isEnt(value)) out.add(value.$ent);
  else if (value && typeof value === 'object') for (const v of Object.values(value)) entsIn(v, out);
  return out;
}
