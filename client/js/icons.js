// Icons by Iconify name ("mdi:carrot"), as inline SVG, with no network: the client's own icons come with it
// (icons.json, written by docs/tools/icons.mjs) and the icons mods use come from the server, which reads
// them from each mod's icons.json. An icon not loaded yet renders as an empty placeholder of the same size
// and is fetched with the next batch; `onLoaded` re-renders once it arrives.

import { esc } from './present.js';

const known = new Map();
const wanted = new Set();
const asked = new Set();
let fetcher = null;
let onLoaded = () => {};
let scheduled = false;
/** Views drawn apart from the page's own render (the character creator), redrawn when icons arrive. */
const listeners = new Set();

/** Calls `fn` whenever icons that were asked for arrive; returns a function that stops it. */
export function onIconsLoaded(fn) {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

/** Loads the client's own icons and sets how to fetch the rest. */
export async function initIcons(fetchNames, loaded) {
  fetcher = fetchNames;
  onLoaded = loaded;
  try {
    const own = await (await fetch('icons.json')).json();
    for (const [k, v] of Object.entries(own)) known.set(k, v);
  } catch {
    /* served from somewhere without icons.json: everything comes from the server */
  }
}

function request(name) {
  if (asked.has(name) || !fetcher) return;
  wanted.add(name);
  if (scheduled) return;
  scheduled = true;
  queueMicrotask(async () => {
    scheduled = false;
    const names = [...wanted];
    wanted.clear();
    names.forEach((n) => asked.add(n));
    try {
      const got = await fetcher(names);
      for (const [k, v] of Object.entries(got)) known.set(k, v);
      if (Object.keys(got).length) {
        onLoaded();
        listeners.forEach((fn) => fn());
      }
    } catch {
      /* not connected: the placeholders stay */
    }
  });
}

/** An icon as inline SVG, in `color` if given (else the text colour). */
export function icon(name, color = '', cls = '') {
  if (!name) return '';
  const ic = known.get(name);
  const style = color ? ` style="color:${esc(color)}"` : '';
  if (!ic) {
    request(name);
    return `<span class="ic ${cls}"${style} aria-hidden="true"></span>`;
  }
  return `<svg class="ic ${cls}"${style} viewBox="0 0 ${ic.width} ${ic.height}" aria-hidden="true">${ic.body}</svg>`;
}
