// Renders every frame of payment.html to PNG through headless Chrome (CDP).
// Usage: node render.mjs <page.html> <outDir> [--times t1,t2,...]
// No dependencies: Node's built-in WebSocket and fetch.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const CHROME = process.env.CHROME ||
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
const [page, outDir, flag, list] = process.argv.slice(2);
if (!page || !outDir) {
  console.error('usage: node render.mjs <page.html> <outDir> [--times t1,t2]');
  process.exit(2);
}
fs.mkdirSync(outDir, { recursive: true });
const profile = fs.mkdtempSync(path.join(path.resolve(outDir), '..', '.chrome-'));
const chrome = spawn(CHROME, [
  '--headless=new', '--remote-debugging-port=0', `--user-data-dir=${profile}`,
  '--hide-scrollbars', '--force-device-scale-factor=1', '--no-first-run',
  '--window-size=1100,700', 'about:blank',
], { stdio: 'ignore' });

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let port;
for (let i = 0; i < 600 && !port; i++) {
  try { port = fs.readFileSync(path.join(profile, 'DevToolsActivePort'), 'utf8').split('\n')[0]; }
  catch { await sleep(50); }
}
if (!port) {
  chrome.kill();
  console.error('Chrome did not start (no DevToolsActivePort after 30 s)');
  process.exit(1);
}
const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
const ws = new WebSocket(targets.find((t) => t.type === 'page').webSocketDebuggerUrl);
await new Promise((r) => ws.addEventListener('open', r, { once: true }));
let nextId = 1;
const pending = new Map();
ws.addEventListener('message', (e) => {
  const m = JSON.parse(e.data);
  if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); }
});
const call = (method, params = {}) => new Promise((resolve, reject) => {
  const id = nextId++;
  pending.set(id, (m) => (m.error ? reject(new Error(JSON.stringify(m.error))) : resolve(m.result)));
  ws.send(JSON.stringify({ id, method, params }));
});
const evaluate = async (expression) => {
  const r = await call('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
  if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails));
  return r.result.value;
};

await call('Page.enable');
await call('Page.navigate', { url: 'file://' + path.resolve(page) + '?render' });
for (let i = 0; i < 200; i++) {
  if (await evaluate('!!window.frameCount').catch(() => false)) break;
  await sleep(50);
}
await evaluate('document.fonts.ready.then(() => true)');

const total = await evaluate('window.frameCount');
const fps = await evaluate('window.FPS');
const times = flag === '--times' ? list.split(',').map(Number) : null;
const jobs = times ? times.map((t) => [Math.round(t * fps), `t${t.toFixed(2)}.png`])
  : Array.from({ length: total }, (_, i) => [i, `f${String(i).padStart(4, '0')}.png`]);
for (const [i, name] of jobs) {
  const url = await evaluate(`window.frameData(${i})`);
  fs.writeFileSync(path.join(outDir, name), Buffer.from(url.split(',')[1], 'base64'));
}
if (!times) {
  const reset = await evaluate('window.plateReset ?? 0.9');
  fs.writeFileSync(path.join(outDir, 'meta.json'), JSON.stringify({ fps, frames: total, reset }));
}
console.log(`${jobs.length} frame(s) of ${total} at ${fps} fps -> ${outDir}`);
ws.close();
const exited = new Promise((r) => chrome.once('exit', r));
chrome.kill();
await exited;
fs.rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
