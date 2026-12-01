// Bundles the Iconify icons the game uses, so that they work with no network (a Pi on its own).
//
// usage: node icons.mjs <iconify-dir> [repo-root]
//
// <iconify-dir> holds Iconify JSON icon sets, each as <prefix>/icons.json or <prefix>/package/icons.json
// (the contents of the npm packages @iconify-json/<prefix>). Every mod directory under <repo-root>/mods gets
// an icons.json with the icons its data and code name ("mdi:carrot"), and the web client gets
// client/icons.json with the icons its own code names. The server serves mods' icons to clients by name.
// Run it again whenever a mod starts using an icon; it reports names it cannot find.
import { readFileSync, writeFileSync, readdirSync, existsSync, statSync, rmSync } from 'node:fs';
import { join } from 'node:path';

const [iconDir, root = '.'] = process.argv.slice(2);
if (!iconDir) {
  console.error('usage: node icons.mjs <iconify-dir> [repo-root]');
  process.exit(2);
}

const sets = new Map();
for (const prefix of readdirSync(iconDir)) {
  for (const p of [join(iconDir, prefix, 'icons.json'), join(iconDir, prefix, 'package', 'icons.json')]) {
    if (existsSync(p)) {
      const s = JSON.parse(readFileSync(p, 'utf8'));
      sets.set(s.prefix, s);
      break;
    }
  }
}

/** An icon as `{body, width, height}`, following aliases; undefined if the set does not have it. */
function icon(name) {
  const i = name.indexOf(':');
  const set = sets.get(name.slice(0, i));
  if (!set) return undefined;
  let key = name.slice(i + 1);
  for (let n = 0; n < 8 && set.aliases && set.aliases[key] && !set.icons[key]; n++) key = set.aliases[key].parent;
  const ic = set.icons[key];
  if (!ic) return undefined;
  return { body: ic.body, width: ic.width || set.width || 16, height: ic.height || set.height || 16 };
}

function files(dir, exts, out = []) {
  if (!existsSync(dir)) return out;
  for (const f of readdirSync(dir)) {
    const p = join(dir, f);
    if (statSync(p).isDirectory()) files(p, exts, out);
    else if (exts.some((e) => f.endsWith(e))) out.push(p);
  }
  return out;
}

const NAME = /["'`]([a-z0-9]+(?:-[a-z0-9]+)*:[a-z0-9]+(?:-[a-z0-9]+)*)["'`]/g;
let missing = 0;

function bundle(sources, out) {
  const found = {};
  for (const f of sources) {
    for (const m of readFileSync(f, 'utf8').matchAll(NAME)) {
      const name = m[1];
      if (!sets.has(name.slice(0, name.indexOf(':')))) continue;
      const ic = icon(name);
      if (ic) found[name] = ic;
      else {
        console.error(`${f}: no icon ${name}`);
        missing++;
      }
    }
  }
  const names = Object.keys(found).sort();
  if (!names.length) {
    if (existsSync(out)) rmSync(out);
    return;
  }
  writeFileSync(out, JSON.stringify(Object.fromEntries(names.map((n) => [n, found[n]]))) + '\n');
  console.log(`${out}: ${names.length} icons`);
}

for (const m of readdirSync(join(root, 'mods'))) {
  const dir = join(root, 'mods', m);
  if (!existsSync(join(dir, 'mod.toml'))) continue;
  bundle([...files(join(dir, 'data'), ['.toml']), ...files(join(dir, 'src'), ['.rs'])], join(dir, 'icons.json'));
}
bundle(files(join(root, 'client', 'js'), ['.js']), join(root, 'client', 'icons.json'));
process.exit(missing ? 1 : 0);
