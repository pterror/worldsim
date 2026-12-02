// Things in their own colour, legibly: a name is written in the colour of what it names, at a contrast of
// at least 7:1 (WCAG AAA) against what it stands on. A colour that already reads on the dark surfaces is
// used as it is. One that does not is either filled in, as itself, behind words in a light tint of it (black,
// navy, burgundy), or written lighter on the dark surfaces, whichever moves it less in lightness: keeping its
// hue, the fill is darkened or the words lightened only as far as they must be. Nothing stands on a light
// patch.

import { esc } from './present.js';

const AAA = 7;
/** The lightest surface a name stands on (raised cards); darker ones contrast more. */
const SURFACE = [0x25, 0x2a, 0x31];
const WHITE = [0xff, 0xff, 0xff];

const cache = new Map();

function parse(hex) {
  const m = /^#?([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(String(hex).trim());
  if (!m) return null;
  let h = m[1];
  if (h.length === 3) h = [...h].map((c) => c + c).join('');
  return [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16));
}

function lin(c) {
  const s = c / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
}

function luminance([r, g, b]) {
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

function contrast(a, b) {
  const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
}

function toHsl([r, g, b]) {
  const [R, G, B] = [r / 255, g / 255, b / 255];
  const max = Math.max(R, G, B);
  const min = Math.min(R, G, B);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, l];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  const h = max === R ? (G - B) / d + (G < B ? 6 : 0) : max === G ? (B - R) / d + 2 : (R - G) / d + 4;
  return [h / 6, s, l];
}

function fromHsl([h, s, l]) {
  if (s === 0) return [l, l, l].map((v) => Math.round(v * 255));
  const q = l < 0.5 ? l * (1 + s) : l + s - l * s;
  const p = 2 * l - q;
  const f = (t) => {
    if (t < 0) t += 1;
    if (t > 1) t -= 1;
    if (t < 1 / 6) return p + (q - p) * 6 * t;
    if (t < 1 / 2) return q;
    if (t < 2 / 3) return p + (q - p) * (2 / 3 - t) * 6;
    return p;
  };
  return [f(h + 1 / 3), f(h), f(h - 1 / 3)].map((v) => Math.round(v * 255));
}

function css([r, g, b]) {
  return `#${[r, g, b].map((v) => v.toString(16).padStart(2, '0')).join('')}`;
}

/** `rgb` moved in lightness towards `toward` (0 or 1) just far enough to reach AAA against `bg`. */
function shift(rgb, bg, toward) {
  const [h, s, l] = toHsl(rgb);
  let lo = l;
  let hi = toward;
  for (let i = 0; i < 24; i++) {
    const mid = (lo + hi) / 2;
    if (contrast(fromHsl([h, s, mid]), bg) >= AAA) hi = mid;
    else lo = mid;
  }
  return fromHsl([h, s, hi]);
}

/** HSL lightness of the tint words are written in on a fill of their colour: light, like the UI's text. */
const TINT = 0.88;

/** The words on a fill of `fill`: a light tint of its hue, at least AAA against it. */
function tint(fill) {
  const [h, s] = toHsl(fill);
  const t = fromHsl([h, s, TINT]);
  return contrast(t, fill) >= AAA ? t : shift(fill, fill, 1);
}

/**
 * How to write something in colour `hex`: `{ style, filled }`, where `style` is CSS for the element holding
 * the words (and its icon), and `filled` says it is filled with the colour, its words in a light tint of it.
 * Empty for no colour.
 */
export function paint(hex) {
  if (!hex) return { style: '', filled: false };
  if (cache.has(hex)) return cache.get(hex);
  const rgb = parse(hex);
  let out;
  if (!rgb) out = { style: '', filled: false };
  else if (contrast(rgb, SURFACE) >= AAA) out = { style: `color:${css(rgb)}`, filled: false };
  else {
    const fill = contrast(rgb, WHITE) >= AAA ? rgb : shift(rgb, WHITE, 0);
    const lifted = shift(rgb, SURFACE, 1);
    const moved = (c) => Math.abs(toHsl(c)[2] - toHsl(rgb)[2]);
    out =
      moved(fill) <= moved(lifted)
        ? { style: `color:${css(tint(fill))};background:${css(fill)}`, filled: true }
        : { style: `color:${css(lifted)}`, filled: false };
  }
  cache.set(hex, out);
  return out;
}

/** Attributes for an element written in colour `hex`: a class and a style. */
export function paintAttrs(hex, cls = 'paint') {
  const p = paint(hex);
  if (!p.style) return ` class="${cls}"`;
  return ` class="${cls}${p.filled ? ' colour-fill' : ''}" style="${esc(p.style)}"`;
}
