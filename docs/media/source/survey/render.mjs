// Renders a sheet of the survey film through headless Chrome (CDP).
//   node render.mjs <page.html> <outDir> --times t1,t2,...   stills as PNG
//   node render.mjs <page.html> <out.mkv> --video            every frame, piped
//                                                            to ffmpeg, lossless
// In --video mode it also writes <out>.json: the sheet's duration, captions
// and cues, which the score and the final cut read.
// No dependencies: Node's built-in WebSocket and fetch. Needs Chrome and ffmpeg.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const CHROME = process.env.CHROME ||
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
const [page, out, mode, list] = process.argv.slice(2);
if (!page || !out || !['--times', '--video'].includes(mode)) {
  console.error('usage: node render.mjs <page.html> <outDir> --times t1,t2 | <out.mkv> --video');
  process.exit(2);
}
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'survey-chrome-'));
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
if (!port) { chrome.kill(); console.error('Chrome did not start'); process.exit(1); }
const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
const ws = new WebSocket(targets.find((t) => t.type === 'page').webSocketDebuggerUrl);
await new Promise((r) => ws.addEventListener('open', r, { once: true }));
let nextId = 1;
const pending = new Map();
const errors = [];
ws.addEventListener('message', (e) => {
  const m = JSON.parse(e.data);
  if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); }
  if (m.method === 'Runtime.exceptionThrown') errors.push(m.params.exceptionDetails);
});
const call = (method, params = {}) => new Promise((resolve, reject) => {
  const id = nextId++;
  pending.set(id, (m) => (m.error ? reject(new Error(JSON.stringify(m.error))) : resolve(m.result)));
  ws.send(JSON.stringify({ id, method, params }));
});
const evaluate = async (expression) => {
  const r = await call('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
  if (r.exceptionDetails) {
    const d = r.exceptionDetails;
    throw new Error(`${d.exception?.description || d.text} (line ${d.lineNumber})`);
  }
  return r.result.value;
};
const quit = async (code) => {
  try { ws.close(); } catch {}
  const exited = new Promise((r) => chrome.once('exit', r));
  chrome.kill(); await exited;
  fs.rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  process.exit(code);
};

await call('Runtime.enable');
await call('Page.enable');
await call('Page.navigate', { url: 'file://' + path.resolve(page) + '?render' });
let ready = false;
for (let i = 0; i < 200 && !ready; i++) {
  ready = await evaluate('!!window.frameCount').catch(() => false);
  if (!ready) await sleep(50);
}
if (!ready) {
  console.error(`${page}: the sheet did not start.`);
  for (const d of errors) console.error('  ' + (d.exception?.description || d.text) + ` (${(d.url || '').split('/').pop()}:${d.lineNumber + 1})`);
  await quit(1);
}
await evaluate('document.fonts.ready.then(() => true)');
const total = await evaluate('window.frameCount');
const fps = await evaluate('window.FPS');
const png = async (i) => {
  try { return Buffer.from((await evaluate(`window.frameData(${i})`)).split(',')[1], 'base64'); }
  catch (e) { throw new Error(`frame ${i} (t = ${(i / fps).toFixed(2)} s): ${e.message}`); }
};

try {
  if (mode === '--times') {
    fs.mkdirSync(out, { recursive: true });
    for (const t of list.split(',').map(Number)) {
      fs.writeFileSync(path.join(out, `t${t.toFixed(2).padStart(6, '0')}.png`), await png(Math.min(total - 1, Math.round(t * fps))));
    }
    console.log(`${list.split(',').length} still(s) of ${path.basename(page)} -> ${out}`);
  } else {
    const meta = await evaluate('window.sheetMeta');
    fs.writeFileSync(out.replace(/\.\w+$/, '.json'), JSON.stringify({ ...meta, fps, frames: total }));
    const ff = spawn('ffmpeg', ['-v', 'error', '-y', '-f', 'image2pipe', '-framerate', String(fps), '-c:v', 'png', '-i', '-',
      '-c:v', 'libx264', '-preset', 'ultrafast', '-qp', '0', '-pix_fmt', 'yuv444p', out], { stdio: ['pipe', 'inherit', 'inherit'] });
    const done = new Promise((r) => ff.once('exit', r));
    const t0 = Date.now();
    for (let i = 0; i < total; i++) {
      if (!ff.stdin.write(await png(i))) await new Promise((r) => ff.stdin.once('drain', r));
      if (i % 300 === 299) console.log(`  ${path.basename(page)}: ${i + 1}/${total}`);
    }
    ff.stdin.end();
    const code = await done;
    if (code !== 0) throw new Error('ffmpeg exited with ' + code);
    console.log(`${path.basename(page)}: ${total} frames at ${fps} fps in ${((Date.now() - t0) / 1000).toFixed(0)} s -> ${out}`);
  }
} catch (e) {
  console.error(`${page}: ${e.message}`);
  await quit(1);
}
await quit(0);
