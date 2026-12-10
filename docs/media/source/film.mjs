// Cuts the plates into one film: each plate once (without its loop
// crossfade), joined by short crossfades. Usage:
//   node film.mjs <framesRoot> <out.mp4> <plate> [<plate> ...]
// where <framesRoot>/<plate>/ holds f0000.png ... and meta.json from render.mjs.
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const [root, out, ...plates] = process.argv.slice(2);
const FADE = 0.8, WIDTH = 1280;
const args = ['-v', 'error', '-y'];
const lens = plates.map((p) => {
  const m = JSON.parse(fs.readFileSync(path.join(root, p, 'meta.json'), 'utf8'));
  const len = (m.frames - Math.round(m.reset * m.fps)) / m.fps;
  args.push('-framerate', String(m.fps), '-t', len.toFixed(3), '-i', path.join(root, p, 'f%04d.png'));
  return len;
});
const f = [];
plates.forEach((_, i) => f.push(`[${i}:v]scale=${WIDTH}:-2:flags=lanczos,format=yuv420p,setsar=1[s${i}]`));
let prev = 's0', at = 0;
for (let i = 1; i < plates.length; i++) {
  at += lens[i - 1] - FADE;
  f.push(`[${prev}][s${i}]xfade=transition=slideleft:duration=${FADE}:offset=${at.toFixed(3)}[x${i}]`);
  prev = `x${i}`;
}
args.push('-filter_complex', f.join(';'), '-map', `[${prev}]`,
  '-c:v', 'libx264', '-preset', 'slow', '-crf', '23', '-tune', 'animation', '-pix_fmt', 'yuv420p', '-movflags', '+faststart', out);
const r = spawnSync('ffmpeg', args, { stdio: 'inherit' });
if (r.status !== 0) process.exit(r.status ?? 1);
const total = lens.reduce((a, b) => a + b, 0) - FADE * (plates.length - 1);
console.log(`${out}: ${plates.length} plates, ${total.toFixed(1)} s`);
