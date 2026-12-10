// Cuts the rendered sheets into the film and lays the score under it.
//   node cut.mjs <workDir> <out.mp4> [--clips <dir>] <sheet> [<sheet> ...]
// <workDir>/<sheet>.mkv and <sheet>.json come from render.mjs --video.
// Sheets are joined by a short page slide, as the plates film is. Writes the
// film, <out>.srt (the captions with film times; this is also the narration
// script, should a voice be added), and <workDir>/timeline.json for the score.
// With --clips, each sheet is also cut out of the film as its own clip.
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const args = process.argv.slice(2);
const [work, out] = args.splice(0, 2);
let clips = null;
if (args[0] === '--clips') { clips = args[1]; args.splice(0, 2); }
const sheets = args;
if (!work || !out || !sheets.length) { console.error('usage: node cut.mjs <workDir> <out.mp4> [--clips <dir>] <sheet> ...'); process.exit(2); }
const here = path.dirname(new URL(import.meta.url).pathname);
const FADE = 0.8;
const run = (cmd, a) => { const r = spawnSync(cmd, a, { stdio: 'inherit' }); if (r.status !== 0) process.exit(r.status ?? 1); };

// where each sheet starts in the film
const metas = sheets.map((s) => JSON.parse(fs.readFileSync(path.join(work, s + '.json'), 'utf8')));
let at = 0;
const timeline = metas.map((m, i) => { const start = at; at += m.dur - FADE; return { id: sheets[i], start, dur: m.dur, mood: m.mood, cues: m.cues }; });
const total = at + FADE;
fs.writeFileSync(path.join(work, 'timeline.json'), JSON.stringify({ total, sheets: timeline }, null, 1));

// the score
const wav = path.join(work, 'score.wav');
run('node', [path.join(here, 'score.mjs'), path.join(work, 'timeline.json'), wav]);

// the cut
const ff = ['-v', 'error', '-y'];
sheets.forEach((s) => ff.push('-i', path.join(work, s + '.mkv')));
ff.push('-i', wav);
const f = sheets.map((_, i) => `[${i}:v]setsar=1,settb=AVTB[s${i}]`);
let prev = 's0';
for (let i = 1; i < sheets.length; i++) {
  f.push(`[${prev}][s${i}]xfade=transition=slideleft:duration=${FADE}:offset=${timeline[i].start.toFixed(3)}[x${i}]`);
  prev = `x${i}`;
}
f.push(`[${prev}]format=yuv420p[v]`);
ff.push('-filter_complex', f.join(';'), '-map', '[v]', '-map', `${sheets.length}:a`,
  '-c:v', 'libx264', '-preset', 'slow', '-crf', '17', '-tune', 'animation', '-pix_fmt', 'yuv420p',
  '-af', 'highshelf=f=2600:g=4', '-c:a', 'aac', '-b:a', '192k', '-t', total.toFixed(3), '-movflags', '+faststart', out);
run('ffmpeg', ff);

// the captions, with film times
const stamp = (t) => { const ms = Math.round(t * 1000), p = (n, w = 2) => String(n).padStart(w, '0'); return `${p(Math.floor(ms / 3600000))}:${p(Math.floor(ms / 60000) % 60)}:${p(Math.floor(ms / 1000) % 60)},${p(ms % 1000, 3)}`; };
const lines = []; let n = 1;
metas.forEach((m, i) => {
  const s0 = timeline[i].start, last = i === metas.length - 1;
  m.captions.forEach(([t, msg], k) => {
    const a = s0 + (k === 0 && i > 0 ? FADE / 2 : t);
    const b = k + 1 < m.captions.length ? s0 + m.captions[k + 1][0] : s0 + m.dur - (last ? 0 : FADE / 2);
    lines.push(`${n++}\n${stamp(a)} --> ${stamp(b - 0.05)}\n${msg}\n`);
  });
});
fs.writeFileSync(out.replace(/\.\w+$/, '.srt'), lines.join('\n'));

// each sheet as its own clip, cut from the film so that it keeps its music
if (clips) {
  fs.mkdirSync(clips, { recursive: true });
  timeline.forEach((s, i) => {
    const a = i === 0 ? 0 : s.start + FADE / 2, b = i === timeline.length - 1 ? total : s.start + s.dur - FADE / 2;
    run('ffmpeg', ['-v', 'error', '-y', '-ss', a.toFixed(3), '-i', out, '-t', (b - a).toFixed(3),
      '-c:v', 'libx264', '-preset', 'slow', '-crf', '19', '-tune', 'animation', '-pix_fmt', 'yuv420p',
      '-af', `afade=t=in:d=0.4,afade=t=out:st=${(b - a - 0.6).toFixed(3)}:d=0.6`, '-c:a', 'aac', '-b:a', '160k', '-movflags', '+faststart',
      path.join(clips, `survey-${s.id}.mp4`)]);
  });
}
const mm = Math.floor(total / 60), ss = (total % 60).toFixed(1).padStart(4, '0');
console.log(`${out}: ${sheets.length} sheets, ${mm}:${ss}`);
