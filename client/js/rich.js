// Renders rich text: the data structure every mod describes things in (see `base::rich`). A value is a
// string, a list of values, or a span carrying any of text, children, a reference, an icon, a colour, a
// tone, emphasis, a glow, a tooltip, a felt magnitude or the look of a tag. Nothing is parsed.

import { esc } from './present.js';
import { icon } from './icons.js';
import { paint, mainColor } from './color.js';

/** Rich text as HTML. */
export function rich(r) {
  if (r === null || r === undefined) return '';
  if (typeof r === 'string') return esc(r);
  if (Array.isArray(r)) return r.map(rich).join('');
  return span(r);
}

/** Rich text as plain words. */
export function plain(r) {
  if (r === null || r === undefined) return '';
  if (typeof r === 'string') return r;
  if (Array.isArray(r)) return r.map(plain).join('');
  return `${r.text || ''}${(r.of || []).map(plain).join('')}`;
}

function span(s) {
  // A colour is the colour of what the words name (a garment, a hair shade): icon and words are written in
  // it, legibly (`paint`). A tag's colour is its badge's.
  const painted = s.color && !s.tag ? paint(s.color) : null;
  const inner = `${s.icon ? icon(s.icon) : ''}${s.text ? esc(s.text) : ''}${(s.of || []).map(rich).join('')}${
    s.gauge !== undefined && s.gauge !== null ? meter(s.gauge, s.tone) : ''
  }`;
  const cls = ['rt'];
  if (s.tone) cls.push(`tone-${s.tone}`);
  if (s.strong) cls.push('strong');
  if (s.em) cls.push('em');
  if (s.tag) cls.push('tag');
  if (s.glow) cls.push('glow');
  if (painted?.filled) cls.push('colour-fill');
  const style = [];
  if (s.tag && s.color) style.push(`--tag:${mainColor(s.color)}`);
  if (painted?.style) style.push(painted.style);
  if (s.glow) style.push(`--glow:${s.glow}`);
  const st = style.length ? ` style="${esc(style.join(';'))}"` : '';
  const tip = s.tip ? ` data-tip="${esc(rich(s.tip))}"` : '';
  if (s.ref !== undefined && s.ref !== null)
    return `<a class="ent" data-ent="${s.ref}" href="#"${tip}><span class="${cls.join(' ')}"${st}>${inner}</span></a>`;
  return `<span class="${cls.join(' ')}"${st}${tip}>${inner}</span>`;
}

/** A felt magnitude in [0, 1], as a small meter. */
export function meter(v, tone = '') {
  const pct = Math.round(Math.max(0, Math.min(1, v)) * 100);
  return `<span class="meter ${tone ? `tone-${esc(tone)}` : ''}" aria-hidden="true"><span style="width:${pct}%"></span></span>`;
}

/** A tooltip for one element: shown on hover or focus, positioned beside it. One element serves all. */
export function bindTips() {
  const tip = document.createElement('div');
  tip.className = 'tip';
  tip.hidden = true;
  document.body.appendChild(tip);
  let at = null;
  const show = (el) => {
    const html = el.getAttribute('data-tip');
    if (!html) return;
    at = el;
    tip.innerHTML = html;
    tip.hidden = false;
    const r = el.getBoundingClientRect();
    const t = tip.getBoundingClientRect();
    const left = Math.max(8, Math.min(r.left, innerWidth - t.width - 8));
    const below = r.bottom + 6 + t.height < innerHeight;
    tip.style.left = `${left}px`;
    tip.style.top = `${below ? r.bottom + 6 : Math.max(8, r.top - t.height - 6)}px`;
  };
  const hide = () => {
    at = null;
    tip.hidden = true;
  };
  document.addEventListener('pointerover', (ev) => {
    const el = ev.target.closest && ev.target.closest('[data-tip]');
    if (el && el !== at) show(el);
    else if (!el && at) hide();
  });
  document.addEventListener('focusin', (ev) => {
    const el = ev.target.closest && ev.target.closest('[data-tip]');
    if (el) show(el);
  });
  document.addEventListener('focusout', hide);
  document.addEventListener('pointerdown', hide);
}
