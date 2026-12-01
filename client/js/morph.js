// Patches a live DOM subtree to match new HTML, so that views re-render without losing scroll positions,
// focus, open details or hover, and so that values that change can be highlighted where they stand.
//
// Children with `data-key` are matched by key; others by position and tag. An element with `data-keep`
// is left alone once created (it owns its own DOM, like the composer's input).

const FLASH_MS = 1600;

export function morph(target, html) {
  const next = document.createElement(target.tagName);
  next.innerHTML = html;
  patchChildren(target, next);
}

function keyOf(n) {
  return n.nodeType === 1 ? n.getAttribute('data-key') : null;
}

function same(a, b) {
  if (a.nodeType !== b.nodeType) return false;
  if (a.nodeType !== 1) return true;
  if (a.tagName !== b.tagName) return false;
  return keyOf(a) === keyOf(b);
}

function patchChildren(live, next) {
  const keyed = new Map();
  for (const c of live.childNodes) {
    const k = keyOf(c);
    if (k !== null) keyed.set(k, c);
  }
  let cursor = live.firstChild;
  for (const want of [...next.childNodes]) {
    const k = keyOf(want);
    let match = null;
    if (k !== null) {
      match = keyed.get(k) || null;
      if (match && !same(match, want)) match = null;
    } else if (cursor && keyOf(cursor) === null && same(cursor, want)) {
      match = cursor;
    }
    if (!match) {
      live.insertBefore(want, cursor);
      continue;
    }
    if (match !== cursor) live.insertBefore(match, cursor);
    else cursor = cursor.nextSibling;
    if (k !== null) keyed.delete(k);
    patchNode(match, want);
  }
  while (cursor) {
    const after = cursor.nextSibling;
    live.removeChild(cursor);
    cursor = after;
  }
}

function patchNode(live, next) {
  if (live.nodeType === 3 || live.nodeType === 8) {
    if (live.nodeValue !== next.nodeValue) {
      live.nodeValue = next.nodeValue;
      flash(live.parentElement);
    }
    return;
  }
  if (live.hasAttribute('data-keep')) return;
  // `open` belongs to the viewer (a <details> they expanded); `class` is set below.
  const owned = (name) => name === 'open' || name === 'class';
  for (const { name } of [...live.attributes]) {
    if (!owned(name) && !next.hasAttribute(name)) live.removeAttribute(name);
  }
  for (const { name, value } of [...next.attributes]) {
    if (!owned(name) && live.getAttribute(name) !== value) live.setAttribute(name, value);
  }
  const flashing = live.classList.contains('flash');
  const cls = next.getAttribute('class');
  if (cls === null) live.removeAttribute('class');
  else live.setAttribute('class', cls);
  if (flashing) live.classList.add('flash');
  patchChildren(live, next);
}

function flash(el) {
  if (!el || el.closest('[data-noflash]')) return;
  el.classList.remove('flash');
  void el.offsetWidth;
  el.classList.add('flash');
  clearTimeout(el._flashTimer);
  el._flashTimer = setTimeout(() => el.classList.remove('flash'), FLASH_MS);
}
