// Things in their own colour, legibly: a name is written in the colour of what it names, at a contrast of
// at least 7:1 (WCAG AAA) against what it stands on. A colour that already reads on the dark surfaces is
// used as it is. One that does not is either filled in, as itself, behind words in a light tint of it (black,
// navy, burgundy), or written lighter on the dark surfaces, whichever moves it less in lightness: keeping its
// hue, the fill is darkened or the words lightened only as far as they must be. Nothing stands on a light
// patch.
//
// A colour is one CSS colour or several in a pattern (`base::rich::Color`): `{ pattern, of: [{ color, share
// }] }`. A pattern is drawn as itself, in the words or in their fill, each of its colours made legible the
// same way and all of them the same way (all written, or all filled).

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

/** The colour most of `color` is: itself, or the largest share of a pattern. */
export function mainColor(color) {
  if (!color || typeof color === 'string') return color || '';
  const of = color.of || [];
  return of.reduce((a, b) => (b.share > a.share ? b : a), of[0] || { color: '' }).color;
}

/** The colours of `color` with their shares (summing to 1), parsed; empty when none parse. */
function parts(color) {
  const list = typeof color === 'string' ? [{ color, share: 1 }] : color.of || [];
  const parsed = list.map((p) => ({ rgb: parse(p.color), share: Math.max(0, p.share || 0) })).filter((p) => p.rgb && p.share > 0);
  const total = parsed.reduce((s, p) => s + p.share, 0);
  return parsed.map((p) => ({ ...p, share: p.share / total }));
}

/**
 * CSS painting `pattern` in `cols` (CSS colours in the pattern's order, with shares): a background of
 * gradients. Lengthwise patterns run along the words, root or top first.
 */
function patternCss(pattern, cols) {
  const ground = cols[0].css;
  const rest = cols.slice(1);
  const cumulative = (fn) => {
    let at = 0;
    return cols.map((c) => {
      const from = at;
      at += c.share * 100;
      return fn(c, from, at);
    });
  };
  switch (pattern) {
    case 'graded':
      return `linear-gradient(90deg, ${cumulative((c, a, b) => `${c.css} ${((a + b) / 2).toFixed(1)}%`).join(', ')})`;
    case 'banded':
      return `linear-gradient(90deg, ${cumulative((c, a, b) => `${c.css} ${a.toFixed(1)}% ${b.toFixed(1)}%`).join(', ')})`;
    case 'striped': {
      const period = 3 * cols.length;
      return `repeating-linear-gradient(180deg, ${cumulative((c, a, b) => `${c.css} ${((a * period) / 100).toFixed(2)}px ${((b * period) / 100).toFixed(2)}px`).join(', ')})`;
    }
    case 'checked':
      return `${rest
        .flatMap((c) => [0, 90].map((deg) => `repeating-linear-gradient(${deg}deg, ${c.css} 0 3px, transparent 3px 6px)`))
        .join(', ')}, ${ground}`;
    case 'streaked':
      return `${rest
        .map((c, i) => {
          const w = Math.max(0.6, c.share * 4).toFixed(2);
          return `repeating-linear-gradient(${96 + i * 7}deg, transparent 0 ${(3 + i).toFixed(0)}px, ${c.css} ${(3 + i).toFixed(0)}px calc(${3 + i}px + ${w}px))`;
        })
        .join(', ')}, ${ground}`;
    case 'printed':
      return `${rest
        .map((c, i) => `radial-gradient(circle at ${2 + i * 3}px ${3 + i * 2}px, ${c.css} 1.6px, transparent 2px) 0 0 / 7px 7px`)
        .join(', ')}, ${ground}`;
    default: {
      // Flecked: specks of each over the largest share, each speck's area in proportion to its share.
      const sorted = [...cols].sort((a, b) => b.share - a.share);
      const specks = sorted.slice(1).map((c, i) => {
        const r = Math.max(0.5, Math.sqrt((c.share * 9) / Math.PI)).toFixed(2);
        return `radial-gradient(circle at ${1 + i}px ${2 - i}px, ${c.css} ${r}px, transparent calc(${r}px + 0.3px)) 0 0 / 3px 3px`;
      });
      return `${specks.join(', ')}, ${sorted[0].css}`;
    }
  }
}

/**
 * How to write something in colour `color` (a CSS colour or a pattern): `{ style, filled }`, where `style`
 * is CSS for the element holding the words (and its icon), and `filled` says it is filled with the colour,
 * its words in a light tint of it. Empty for no colour.
 */
export function paint(color) {
  if (!color) return { style: '', filled: false };
  const key = typeof color === 'string' ? color : JSON.stringify(color);
  if (cache.has(key)) return cache.get(key);
  const ps = parts(color);
  let out;
  if (!ps.length) out = { style: '', filled: false };
  else if (ps.length === 1 || typeof color === 'string') out = paintOne(ps[0].rgb);
  else out = paintPattern(color.pattern, ps);
  cache.set(key, out);
  return out;
}

function paintOne(rgb) {
  if (contrast(rgb, SURFACE) >= AAA) return { style: `color:${css(rgb)}`, filled: false };
  const fill = contrast(rgb, WHITE) >= AAA ? rgb : shift(rgb, WHITE, 0);
  const lifted = shift(rgb, SURFACE, 1);
  const moved = (c) => Math.abs(toHsl(c)[2] - toHsl(rgb)[2]);
  return moved(fill) <= moved(lifted)
    ? { style: `color:${css(tint(fill))};background:${css(fill)}`, filled: true }
    : { style: `color:${css(lifted)}`, filled: false };
}

/**
 * A pattern: written in its colours where they all read on the dark surfaces (lightened as far as they
 * must be), or filled with them behind words in a light tint of the main one, whichever moves its colours
 * less in lightness.
 */
function paintPattern(pattern, ps) {
  const moved = (from, to) => Math.abs(toHsl(to)[2] - toHsl(from)[2]);
  const lifted = ps.map((p) => (contrast(p.rgb, SURFACE) >= AAA ? p.rgb : shift(p.rgb, SURFACE, 1)));
  const fills = ps.map((p) => (contrast(p.rgb, WHITE) >= AAA ? p.rgb : shift(p.rgb, WHITE, 0)));
  const liftMoved = Math.max(...ps.map((p, i) => moved(p.rgb, lifted[i])));
  const fillMoved = Math.max(...ps.map((p, i) => moved(p.rgb, fills[i])));
  const main = ps.reduce((a, b, i) => (b.share > ps[a].share ? i : a), 0);
  const cols = (list) => ps.map((p, i) => ({ css: css(list[i]), share: p.share }));
  if (liftMoved < fillMoved) {
    return {
      style: `color:${css(lifted[main])};background:${patternCss(pattern, cols(lifted))};-webkit-background-clip:text;background-clip:text;-webkit-text-fill-color:transparent`,
      filled: false,
    };
  }
  const t = tint(fills[main]);
  const words = fills.every((f) => contrast(t, f) >= AAA) ? t : WHITE;
  return { style: `color:${css(words)};background:${patternCss(pattern, cols(fills))}`, filled: true };
}

/** Attributes for an element written in colour `color`: a class and a style. */
export function paintAttrs(color, cls = 'paint') {
  const p = paint(color);
  if (!p.style) return ` class="${cls}"`;
  return ` class="${cls}${p.filled ? ' colour-fill' : ''}" style="${esc(p.style)}"`;
}
