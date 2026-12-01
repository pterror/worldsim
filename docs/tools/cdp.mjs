// Drives the worldsim web client in headless Chrome over CDP and saves screenshots.
// usage: node cdp.mjs <chrome-debug-port> <outdir> <steps.json>  (see docs/running.md)
// script: [{"go": url} | {"wait": ms} | {"eval": js} | {"shot": name} | {"key": key} | {"size": [w, h]}]
import { writeFileSync, readFileSync } from 'node:fs';

const [port, outdir, scriptPath] = process.argv.slice(2);
const script = JSON.parse(readFileSync(scriptPath, 'utf8'));
const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
const page = targets.find((t) => t.type === 'page');
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((r) => ws.addEventListener('open', r));
let next = 1;
const pending = new Map();
ws.addEventListener('message', (ev) => {
  const m = JSON.parse(ev.data);
  if (m.id && pending.has(m.id)) {
    pending.get(m.id)(m);
    pending.delete(m.id);
  } else if (m.method === 'Runtime.consoleAPICalled') {
    console.log('console:', m.params.args.map((a) => a.value ?? a.description).join(' '));
  } else if (m.method === 'Runtime.exceptionThrown') {
    console.log('exception:', JSON.stringify(m.params.exceptionDetails).slice(0, 600));
  }
});
const call = (method, params = {}) =>
  new Promise((r) => {
    const id = next++;
    pending.set(id, r);
    ws.send(JSON.stringify({ id, method, params }));
  });
await call('Runtime.enable');
await call('Page.enable');
await call('Emulation.setDeviceMetricsOverride', { width: 1440, height: 1000, deviceScaleFactor: 1, mobile: false });
for (const step of script) {
  if (step.go) await call('Page.navigate', { url: step.go });
  if (step.size) await call('Emulation.setDeviceMetricsOverride', { width: step.size[0], height: step.size[1], deviceScaleFactor: 1, mobile: step.size[0] < 600 });
  if (step.wait) await new Promise((r) => setTimeout(r, step.wait));
  if (step.eval) {
    const r = await call('Runtime.evaluate', { expression: step.eval, awaitPromise: true, returnByValue: true });
    const v = r.result?.result?.value;
    if (v !== undefined) console.log('eval:', typeof v === 'string' ? v : JSON.stringify(v));
    if (r.result?.exceptionDetails) console.log('eval error:', JSON.stringify(r.result.exceptionDetails).slice(0, 400));
  }
  if (step.key) {
    for (const type of ['keyDown', 'keyUp']) await call('Input.dispatchKeyEvent', { type, key: step.key, text: step.key.length === 1 ? step.key : undefined });
  }
  if (step.shot) {
    const r = await call('Page.captureScreenshot', { format: 'png', captureBeyondViewport: false });
    writeFileSync(`${outdir}/${step.shot}.png`, Buffer.from(r.result.data, 'base64'));
    console.log('saved', `${outdir}/${step.shot}.png`);
  }
}
ws.close();
process.exit(0);
