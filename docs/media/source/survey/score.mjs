// The score for the survey film, "What the locks stand on": an original piece
// for music box, felt piano, harp, pizzicato, a soft pad, a quiet bass and a
// clock, synthesized from arithmetic alone. No samples, no dependencies.
//
//   node score.mjs <timeline.json> <out.wav>
//
// timeline.json is { total, sheets: [{ id, start, dur, mood, cues }] }: when
// each sheet starts in the final cut (seconds), its mood, and its cues, which
// are [t, kind] with t counted from the sheet's start. A cue [t, 'mood', name]
// changes the mood inside a sheet. The output is 48 kHz 16-bit stereo, exactly
// `total` seconds long, at about -18 LUFS with peaks under -1.5 dBFS.
//
// The piece keeps one tempo (76 bpm, 4/4) and one key signature: D major and
// its relative B minor. Each mood is a texture over its own chord cycle. A
// change of mood lands on a bar line of the new mood, never more than 0.8 s
// from the requested time: where it is nearer, the old mood's last bar is cut
// to two beats. The old mood stops playing at the line and rings out while
// the new one comes in. Cues are placed exactly, and take their pitches from
// the chord sounding at the time. Everything is seeded, so the same timeline
// always gives the same file.
//
// SCORE_SOLO=pad,bass (or piano, celesta, harp, pizz, tick, cues, room) renders
// only those parts, unlevelled, to check the balance of the mix; SCORE_SOLO=wet
// gives the reverb's return on its own. SCORE_DEBUG=1 prints each mood's level.
import fs from 'node:fs';

const SR = 48000, BPM = 76, BEAT = 60 / BPM, BAR = 4 * BEAT, HALF = 2 * BEAT, TAU = Math.PI * 2;
const TARGET_LUFS = -18, CEILING = Math.pow(10, -2.2 / 20);
// How loud each part is, before the whole mix is brought to the target.
const G = { piano: 0.17, celesta: 0.105, harp: 0.19, pizz: 0.24, tick: 0.065, pad: 0.12, bass: 0.21, cue: 0.13, wet: 3.0 };

const [tlPath, outPath] = process.argv.slice(2);
if (!tlPath || !outPath) { console.error('usage: node score.mjs <timeline.json> <out.wav>'); process.exit(2); }
const started = Date.now();
const timeline = JSON.parse(fs.readFileSync(tlPath, 'utf8'));
const TOTAL = Number(timeline.total), N = Math.round(TOTAL * SR);
if (!(TOTAL > 0)) { console.error(`${tlPath}: "total" must be the length of the film in seconds`); process.exit(2); }
const L = new Float32Array(N), R = new Float32Array(N), SEND = new Float32Array(N);
const SOLO = (process.env.SCORE_SOLO || '').split(',').filter(Boolean);
let CUT = Infinity;                      // when the mood now being played ends
const late = (t) => t >= CUT - 0.03;
const WET_ONLY = SOLO.includes('wet');
const on = (part) => !SOLO.length || WET_ONLY || SOLO.includes(part);

const clamp = (x, a = 0, b = 1) => Math.max(a, Math.min(b, x));
function rng(seed) {
  return function () {
    seed |= 0; seed = (seed + 0x6D2B79F5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
const rnd = rng(20261209), noise = rng(4242);

// ------------------------------------------------------------ notes, chords
const PC = { C: 0, 'C#': 1, D: 2, 'D#': 3, E: 4, F: 5, 'F#': 6, G: 7, 'G#': 8, A: 9, 'A#': 10, B: 11 };
const midi = (s) => { const m = /^([A-G]#?)(\d)$/.exec(s); return PC[m[1]] + 12 * (Number(m[2]) + 1); };
const hz = (m) => 440 * Math.pow(2, (m - 69) / 12);
const QUAL = {
  '': [0, 4, 7], m: [0, 3, 7], m7: [0, 3, 7, 10], maj7: [0, 4, 7, 11], add9: [0, 2, 4, 7], madd9: [0, 2, 3, 7],
  sus4: [0, 5, 7], '7sus4': [0, 5, 7, 10], m9: [0, 3, 7, 10, 2], 7: [0, 4, 7, 10],
};
const CHORD = {};
// 'Bm7', 'D/F#': pitch classes of the chord, and the bass note under it.
function chord(name) {
  if (CHORD[name]) return CHORD[name];
  const [top, slash] = name.split('/'), m = /^([A-G]#?)(.*)$/.exec(top), root = PC[m[1]];
  return (CHORD[name] = { name, root, pcs: QUAL[m[2]].map((i) => (root + i) % 12), bass: slash ? PC[slash] : root });
}
const has = (ch, m) => ch.pcs.includes(((m % 12) + 12) % 12);
const tonesIn = (ch, lo, hi) => { const out = []; for (let m = lo; m <= hi; m++) if (has(ch, m)) out.push(m); return out; };
function nearest(ch, target) {
  let best = target, d = 99;
  for (let m = target - 7; m <= target + 7; m++) if (has(ch, m) && Math.abs(m - target) < d) { d = Math.abs(m - target); best = m; }
  return best;
}
const bassOf = (ch, lo = 38) => ch.bass + 12 * Math.ceil((lo - ch.bass) / 12);
// Close position around a centre, so that successive chords move by step.
// Where that would put two notes a semitone apart (a major seventh under its
// root, a ninth under a minor third), the lower goes up an octave: the colour
// stays and the roughness goes.
function voicing(ch, center) {
  const pcs = ch.pcs.length > 4 ? ch.pcs.slice(1) : ch.pcs;
  const v = pcs.map((pc) => pc + 12 * Math.round((center - pc) / 12)).sort((a, b) => a - b);
  for (let k = 0; k + 1 < v.length; k++) if (v[k + 1] - v[k] === 1) { v[k] += 12; v.sort((a, b) => a - b); k = -1; }
  return v;
}
const SCALE = [1, 2, 4, 6, 7, 9, 11];   // D major
const stepBelow = (m) => { for (let k = m - 1; ; k--) if (SCALE.includes(k % 12)) return k; };

// ------------------------------------------------------------- struck tones
// Everything struck or plucked is a sum of decaying sine partials, each one a
// two-pole resonator: exact pitch, no noise, and cheap. parts are
// [frequency, amplitude, decay time]. With dur, the note is damped after it.
const TMP = new Float32Array(SR * 9);
function modal(t0, parts, o) {
  const { gain = 1, pan = 0, send = 0.25, attack = 0.004, dur = 0, rel = 0.13 } = o;
  const i0 = Math.round(t0 * SR);
  if (i0 < 0 || i0 >= N) return;
  const nOff = dur > 0 ? Math.round(dur * SR) : Infinity, plan = [];
  let len = 0;
  for (const [f, a, tau] of parts) {
    if (f > 0.4 * SR || !a) continue;
    let n = Math.ceil(tau * 6.9 * SR);                         // down to -60 dB
    if (n > nOff) n = Math.min(n, nOff + Math.ceil(rel * 6.9 * SR));
    n = Math.min(n, TMP.length, N - i0);
    plan.push([f, a, tau, n]); if (n > len) len = n;
  }
  if (len < 2) return;
  TMP.fill(0, 0, len);
  for (const [f, a, tau, n] of plan) {
    const w = TAU * f / SR, cw = Math.cos(w), n1 = Math.min(n, nOff);
    let r = Math.exp(-1 / (tau * SR)), c = 2 * r * cw, r2 = r * r, y0 = 0, ym = -a * Math.sin(w) / r;
    for (let k = 0; k < n1; k++) { TMP[k] += y0; const y = c * y0 - r2 * ym; ym = y0; y0 = y; }
    if (n > n1) {
      r = Math.exp(-1 / (Math.min(tau, rel) * SR)); c = 2 * r * cw; r2 = r * r;
      for (let k = n1; k < n; k++) { TMP[k] += y0; const y = c * y0 - r2 * ym; ym = y0; y0 = y; }
    }
  }
  const na = Math.min(len, Math.round(attack * SR));
  for (let k = 0; k < na; k++) TMP[k] *= 0.5 - 0.5 * Math.cos(Math.PI * k / na);
  const nf = Math.min(len, 96);
  for (let k = 0; k < nf; k++) TMP[len - 1 - k] *= k / nf;
  const th = (pan + 1) * Math.PI / 4, gl = gain * Math.cos(th), gr = gain * Math.sin(th), gs = gain * send;
  for (let k = 0; k < len; k++) { const s = TMP[k]; L[i0 + k] += s * gl; R[i0 + k] += s * gr; SEND[i0 + k] += s * gs; }
}
// A felt piano: few, soft partials, a slow hammer, two strings a hair apart.
function piano(t, m, vel, o = {}) {
  if (!on('piano')) return;
  const f = hz(m), t1 = clamp(2.6 * Math.pow(2, -(m - 60) / 26), 0.9, 3.4), bright = 0.56 + 0.45 * vel, parts = [];
  for (let n = 1; n <= 8; n++) {
    const fn = f * n * Math.sqrt(1 + 0.00035 * n * n);
    if (fn > 6500) break;
    const a = Math.pow(n, -1.5) * Math.pow(bright, n - 1), tau = t1 / (1 + 0.5 * (n - 1));
    parts.push([fn, a, tau]);
    if (n <= 2) parts.push([fn * 1.0009, a * 0.5, tau * 0.9]);
  }
  modal(t, parts, { gain: G.piano * vel, pan: o.pan ?? -0.15, send: 0.26, attack: 0.007, dur: o.dur || 0 });
}
// A music box: nearly a pure tone, with the tine's click at the start.
function celesta(t, m, vel, o = {}) {
  if (!on('celesta')) return;
  const f = hz(m), t1 = clamp(1.8 * Math.pow(2, -(m - 76) / 22), 0.5, 2.6);
  const parts = [[f, 1, t1], [f * 1.0006, 0.35, t1], [2 * f, 0.27, t1 * 0.5], [3 * f, 0.09, t1 * 0.3]];
  if (f * 6.27 < 6200) parts.push([f * 6.27, 0.07 * vel, 0.045]);
  modal(t, parts, { gain: G.celesta * vel * (m > 84 ? Math.pow(2, -(m - 84) / 24) : 1), pan: o.pan ?? 0.28, send: 0.42, attack: 0.002 });
}
// A harp string, plucked about a fifth of the way along.
function harp(t, m, vel, o = {}) {
  if (!on('harp')) return;
  const f = hz(m), t1 = clamp(2.1 * Math.pow(2, -(m - 60) / 30), 0.6, 3), parts = [];
  for (let n = 1; n <= 10; n++) {
    if (f * n > 6000) break;
    parts.push([f * n, Math.abs(Math.sin(n * Math.PI * 0.22)) / Math.pow(n, 1.3), t1 / (1 + 0.12 * n * n)]);
  }
  modal(t, parts, { gain: G.harp * vel, pan: o.pan ?? clamp(-0.45 + (m - 50) / 70, -0.5, 0.2), send: 0.32, attack: 0.003 });
}
// Pizzicato: the same string, stopped short.
function pizz(t, m, vel, o = {}) {
  if (!on('pizz')) return;
  const f = hz(m), t1 = clamp(0.4 * Math.pow(2, -(m - 55) / 40), 0.2, 0.55), parts = [];
  for (let n = 1; n <= 9; n++) {
    if (f * n > 5000) break;
    parts.push([f * n, Math.abs(Math.sin(n * Math.PI * 0.3)) / Math.pow(n, 1.7), t1 / (1 + 0.1 * n * n)]);
  }
  modal(t, parts, { gain: G.pizz * vel, pan: o.pan ?? 0.18, send: 0.22, attack: 0.004 });
}
// One beat of the clock's escapement.
function tick(t, kind, vel) {
  if (!on('tick')) return;
  const parts = kind === 'tock' ? [[1650, 1, 0.008], [2500, 0.45, 0.005], [830, 0.5, 0.012]] : [[2250, 1, 0.006], [3350, 0.5, 0.004], [1120, 0.4, 0.009]];
  modal(t, parts, { gain: G.tick * vel, pan: kind === 'tock' ? 0.16 : 0.06, send: 0.18, attack: 0.0004 });
}
// A bell: harmonic enough to sit in the chord, with two bell-like upper partials.
function bell(t, m, vel, o = {}) {
  const f = hz(m), k = o.long ?? 1;
  modal(t, [[f * 0.5, 0.3, 4.4 * k], [f, 1, 3.5 * k], [f * 2, 0.5, 2.6 * k], [f * 3, 0.26, 1.8 * k], [f * 4.2, 0.13, 1.0 * k], [f * 5.4, 0.06, 0.6 * k]],
    { gain: vel, pan: o.pan ?? 0, send: 0.45, attack: 0.004 });
}

// ---------------------------------------------------------- sustained tones
const WT = 4096;
function table(harm) {
  const t = new Float32Array(WT + 1); let peak = 0;
  for (let i = 0; i <= WT; i++) { let s = 0; harm.forEach((a, k) => { s += a * Math.sin(TAU * (k + 1) * i / WT + k * 1.9); }); t[i] = s; peak = Math.max(peak, Math.abs(s)); }
  for (let i = 0; i <= WT; i++) t[i] /= peak;
  return t;
}
const PAD_WT = table([1, 0.5, 0.3, 0.16, 0.09, 0.05, 0.03]), BASS_WT = table([1, 0.45, 0.22, 0.1, 0.05]);
// One wavetable voice from t0 to t1, with a raised-cosine attack and release,
// an optional decay to a sustain level, and an optional slow swell (lfo).
function voice(wt, t0, t1, f, o) {
  const { gain, pan = 0, send = 0, attack, release, decay = 0, sustain = 1, lfo = 0, rate = 0.2, phase = 0, ph0 = 0 } = o;
  const i0 = Math.max(0, Math.round(t0 * SR)), iOff = Math.round(t1 * SR), i1 = Math.min(N, iOff + Math.round(release * SR));
  if (i1 <= i0) return;
  const na = attack * SR, nr = release * SR, nd = decay * SR;
  const env = (i) => {
    const k = i - i0;
    let e = k < na ? 0.5 - 0.5 * Math.cos(Math.PI * k / na) : 1;
    if (nd > 0) e *= sustain + (1 - sustain) * Math.exp(-Math.max(0, k - na) / nd);
    if (i > iOff) e *= i >= iOff + nr ? 0 : 0.5 + 0.5 * Math.cos(Math.PI * (i - iOff) / nr);
    if (lfo > 0) e *= 1 - lfo * (0.5 + 0.5 * Math.sin(TAU * rate * i / SR + phase));
    return e;
  };
  const th = (pan + 1) * Math.PI / 4, gl = gain * Math.cos(th), gr = gain * Math.sin(th), gs = gain * send, inc = f * WT / SR, BLK = 48;
  let ph = (ph0 * WT) % WT, e0 = env(i0);
  for (let i = i0; i < i1; i += BLK) {
    const n = Math.min(BLK, i1 - i), e1 = env(i + n), de = (e1 - e0) / n;
    for (let k = 0; k < n; k++) {
      const x = ph | 0, s = (wt[x] + (wt[x + 1] - wt[x]) * (ph - x)) * (e0 + de * k);
      L[i + k] += s * gl; R[i + k] += s * gr; SEND[i + k] += s * gs;
      ph += inc; if (ph >= WT) ph -= WT;
    }
    e0 = e1;
  }
}
// The pad: each note is three voices a few cents apart, spread left to right.
function padChord(t0, t1, notes, o) {
  if (!on('pad')) return;
  const per = G.pad * o.level / Math.sqrt(notes.length);
  const one = (m, gain, spread) => {
    for (const [cents, side] of [[-5, -1], [4, 1], [0.5, 0]]) {
      voice(PAD_WT, t0, t1, hz(m) * Math.pow(2, cents / 1200), { gain: gain * (side ? 0.62 : 0.5), pan: clamp(0.35 * spread + 0.45 * side, -0.9, 0.9), send: 0.28,
        attack: o.attack, release: o.release, lfo: 0.22, rate: 0.15 + 0.07 * rnd(), phase: TAU * rnd(), ph0: rnd() });
    }
  };
  notes.forEach((m, k) => one(m, per, notes.length > 1 ? (k / (notes.length - 1)) * 2 - 1 : 0));
  if (o.shimmer) one(Math.max(...notes.filter((m) => m <= 72)) + 12, per * 0.32 * o.shimmer, 0.2);   // an octave of air on top
}
function bass(t, m, beats, vel) {
  if (!on('bass') || late(t)) return;
  voice(BASS_WT, t, Math.min(t + beats * BEAT, CUT), hz(m), { gain: G.bass * vel, attack: 0.014, decay: 0.35, sustain: 0.6, release: 0.14, ph0: 0 });
}

// --------------------------------------------------------------- the players
// A touch of looseness in time and touch; the clock alone is exact. Nothing
// is struck once the mood being played has ended (CUT): what was struck
// before then is left to ring.
const jit = (t) => Math.max(0, t + (rnd() - 0.5) * 0.008);
const hv = (v) => v * (0.9 + 0.2 * rnd());
const pno = (t, m, v, o) => { if (!late(t)) piano(jit(t), m, hv(v), o); };
const cel = (t, m, v) => { if (!late(t)) celesta(jit(t), m, hv(v)); };
const hrp = (t, m, v) => { if (!late(t)) harp(jit(t), m, hv(v)); };
const pz = (t, m, v) => { if (!late(t)) pizz(jit(t), m, hv(v)); };
const tk = (t, kind, v) => { if (!late(t)) tick(t, kind, v); };
// How long an accompanying note struck on `beat` is held: to the next change
// of harmony (the half bar if the bar has two chords, else the bar line).
const pedal = (a, b, beat) => ((a === b ? 4 : beat < 2 ? 2 : 4) - beat) * BEAT + 0.12;
// A chord rolled upward on the harp.
function roll(t, ch, lo, hi, vel, gap = 0.055) {
  const T = tonesIn(ch, lo, hi), step = Math.max(1, Math.round(T.length / 6));
  for (let i = 0, k = 0; i < T.length; i += step, k++) hrp(t + k * gap, T[i], vel * (0.8 + 0.05 * k));
}

// ------------------------------------------------------------------- tunes
// A tune is a list of bars; a bar is a list of [beat, note, beats].
const tune = (rows) => rows.map((row) => row.map(([b, n, d]) => [b, midi(n), d]));
// The motif: a rising third and fourth, a falling answer, and a last step
// that is left as a question until the final sheet answers it.
const MOTIF = tune([
  [[0, 'F#5', 1], [1, 'A5', 1], [2, 'D6', 2]],
  [[0, 'C#6', 1], [1, 'B5', 1], [2, 'A5', 1], [3, 'F#5', 1]],
  [[0, 'G5', 1], [1, 'A5', 1], [2, 'E6', 2]],
]);
const PLAIN = tune([
  [[0, 'F#5', 2], [2, 'A5', 2]], [[0, 'F#5', 1], [1, 'E5', 1], [2, 'D5', 2]], [[0, 'B4', 2], [2, 'D5', 1], [3, 'E5', 1]], [[0, 'E5', 2], [2, 'C#5', 2]],
  [[0, 'D5', 2], [2, 'F#5', 2]], [[0, 'G5', 1], [1, 'F#5', 1], [2, 'D5', 2]], [[0, 'E5', 2], [2, 'G5', 1], [3, 'F#5', 1]], [[0, 'E5', 4]],
]);
const ELEGY = tune([
  [[0, 'F#5', 2], [2, 'D5', 1], [3, 'B4', 1]], [[0, 'C#5', 3], [3, 'B4', 1]], [[0, 'B4', 2], [2, 'D5', 2]], [[0, 'C#5', 2], [2, 'A4', 1], [3, 'F#4', 1]],
  [[0, 'B4', 1], [1, 'D5', 1], [2, 'F#5', 2]], [[0, 'D5', 2], [2, 'C#5', 2]], [[0, 'D5', 1], [1, 'E5', 1], [2, 'G5', 2]], [[0, 'F#5', 1.5], [1.5, 'E5', 0.5], [2, 'C#5', 2]],
]);
// Two bars to a chord; every phrase stops short of an answer.
const RUMOUR = [
  [[[1, 'C#5', 2], [3, 'B4', 1]], [[2, 'F#5', 2]]],
  [[[1, 'D5', 2]], [[0, 'C#5', 1], [1, 'B4', 3]]],
  [[[1, 'E5', 2], [3, 'C#5', 1]], [[2, 'A4', 2]]],
  [[[1, 'B4', 1], [2, 'C#5', 2]], [[1, 'E5', 3]]],
].map(tune);
const LEDGER = tune([
  [[0, 'F#5', 1], [1, 'E5', 1], [2, 'D5', 2]], [[0, 'B4', 1], [1, 'C#5', 1], [2, 'D5', 2]], [[0, 'A4', 1], [1, 'B4', 1], [2, 'A4', 2]], [[0, 'E5', 1], [1, 'D5', 1], [2, 'C#5', 2]],
  [[0, 'D5', 1], [1, 'E5', 1], [2, 'F#5', 2]], [[0, 'G5', 1], [1, 'F#5', 1], [2, 'D5', 2]], [[0, 'E5', 1], [1, 'D5', 1], [2, 'B4', 2]], [[0, 'C#5', 2], [2, 'E5', 2]],
]);
const DRIVE = tune([
  [[0, 'F#5', 1.5], [1.5, 'D5', 0.5], [2, 'B4', 2]], [[0, 'G5', 1.5], [1.5, 'D5', 0.5], [2, 'B4', 2]], [[0, 'A5', 1.5], [1.5, 'F#5', 0.5], [2, 'D5', 2]], [[0, 'E5', 1.5], [1.5, 'C#5', 0.5], [2, 'A4', 2]],
  [[0, 'D5', 1], [1, 'F#5', 1], [2, 'B5', 2]], [[0, 'B5', 1.5], [1.5, 'G5', 0.5], [2, 'D5', 2]], [[0, 'A5', 1], [1, 'F#5', 1], [2, 'D5', 1], [3, 'F#5', 1]], [[0, 'E5', 4]],
]);
// The motif again, its harmony settled and its last step answered: A, C#, D.
const RESOLVE = tune([
  [[0, 'F#5', 1], [1, 'A5', 1], [2, 'D6', 2]], [[0, 'D6', 1], [1, 'B5', 1], [2, 'A5', 1], [3, 'F#5', 1]], [[0, 'F#5', 2], [2, 'D5', 2]], [[0, 'B5', 2], [2, 'A5', 1], [3, 'G5', 1]],
  [[0, 'F#5', 1], [1, 'A5', 1], [2, 'D6', 2]], [[0, 'E6', 1], [1, 'D6', 1], [2, 'B5', 1], [3, 'G5', 1]], [[0, 'A5', 2], [2, 'C#6', 2]], [[0, 'D6', 4]],
]);
const CADENCE = tune([[[0, 'A5', 2], [2, 'C#6', 2]]])[0];
const LAST = tune([[[0, 'B5', 1], [1, 'G5', 1], [2, 'A5', 1], [3, 'C#6', 1]]])[0];
// What a tune does in the bar that leads out of its mood.
const turn = (c) => (c.ch[0] !== c.ch[1] ? [[0, midi('E5'), 2], [2, midi('C#5'), 2]] : [[0, midi('E5'), 4]]);

// ------------------------------------------------------------------- moods
// prog is the chord cycle, a bar each (a pair is two chords in one bar); last
// is the chord of the bar that leads into the next mood, and alt replaces it
// when the bar before is already on that chord; off is how far above or below
// the film's average loudness the mood sits, in LU. bar(c) plays one
// bar: c.t is its start, c.i its number within the mood, c.p its place in the
// eight-bar phrase, c.ch its two half-bar chords.
const MOODS = {
  // The title page: the motif on the music box over rolled harp chords. It
  // enters on the second beat, once the opening fade has let the first chord in.
  open: {
    prog: ['D', 'Gmaj7', 'Asus4', 'Asus4'], last: 'Asus4', pad: { center: 62, level: 0.9 }, off: -1.5,
    bar(c) {
      const [a] = c.ch;
      roll(c.t, a, 50, 76, 0.36);
      bass(c.t, bassOf(a), 3.6, 0.45);
      for (const [b, m] of MOTIF[c.i] || []) { cel(c.t + (b + 1) * BEAT, m, 0.62); pno(c.t + (b + 1) * BEAT, m - 12, 0.3); }
    },
  },
  // Explaining, at a walking pace: a rocking piano figure and a plain tune.
  plain: {
    prog: ['D', 'Bm7', 'G', ['Asus4', 'A'], 'D/F#', 'G', 'Em7', 'Asus4'], last: ['Asus4', 'A'], alt: ['G', 'A'], pad: { center: 62, level: 1 }, off: 0,
    bar(c) {
      const [a, b] = c.ch;
      bass(c.t, bassOf(a), 1.9, 0.62);
      bass(c.t + 2 * BEAT, a === b ? nearest(a, bassOf(a) + 7) : bassOf(b), 1.7, 0.5);
      const pat = c.p % 4 === 3 ? [0, 1, 2, 3, 2, 1, 2, 1] : [0, 2, 1, 2, 0, 2, 1, 2];
      for (let k = 0; k < 8; k++) { const T = tonesIn(k < 4 ? a : b, 50, 72); pno(c.t + k * 0.5 * BEAT, T[Math.min(pat[k], T.length - 1)], k % 2 ? 0.26 : 0.34, { dur: pedal(a, b, k * 0.5) }); }
      for (const [bt, m] of c.last ? turn(c) : PLAIN[c.p]) cel(c.t + bt * BEAT, m + 12, 0.62);
    },
  },
  // The cross-section opens: two bars to a chord, the harp climbing through
  // it and coming to rest, a few high notes like lamps being lit.
  survey: {
    prog: ['Gmaj7', 'Gmaj7', 'D/F#', 'D/F#', 'Em9', 'Em9', 'A7sus4', 'A7sus4'], last: 'Asus4', pad: { center: 64, level: 1.1, shimmer: 1 }, off: 0.5,
    bar(c) {
      const [a] = c.ch;
      if (c.i % 2 === 0) {
        bass(c.t, bassOf(a), 7.4, 0.5); pno(c.t, bassOf(a) + 12, 0.34);
        const T = tonesIn(a, 50, 84);
        for (let k = 0; k < 8; k++) hrp(c.t + k * 0.5 * BEAT, T[Math.min(k, T.length - 1)], 0.4 + 0.035 * k);
      } else {
        for (const [bt, tg] of [[0, 79], [1.5, 74], [3, 67]]) hrp(c.t + bt * BEAT, nearest(a, tg), 0.4);
        cel(c.t + BEAT, nearest(a, 88), 0.55); cel(c.t + 2.5 * BEAT, nearest(a, 93), 0.42);
      }
    },
  },
  // How locks have died: a lament bass, pizzicato, and a tune with a wry turn.
  elegy: {
    prog: ['Bm', 'Bm/A', 'G', 'F#m', 'Bm', 'Bm/A', 'Em7', 'F#m7'], last: 'F#m', alt: ['Em7', 'F#m'], pad: { center: 59, level: 0.85 }, off: -1,
    bar(c) {
      const [a] = c.ch, low = bassOf(a, 42);
      pz(c.t, low, 0.75); bass(c.t, low, 1.6, 0.42);
      voicing(a, 61).slice(0, 3).forEach((m, k) => pz(c.t + 2 * BEAT + k * 0.014, m, 0.45));
      if (c.p % 2 === 1) pz(c.t + 3.5 * BEAT, nearest(a, 57), 0.36);
      (c.last ? ELEGY[3] : ELEGY[c.p]).forEach(([bt, m], k) => {
        if (k === 0 && c.p % 4 === 0 && !c.last) pno(c.t - 0.075, stepBelow(m), 0.3);   // a grace note
        pno(c.t + bt * BEAT, m, 0.56);
      });
      if (c.p % 4 === 3 && !c.last) cel(c.t + 3 * BEAT, nearest(a, 90), 0.34);
    },
  },
  // The quantum threat: a pulse on a low B that never moves, open fifths
  // stacked over it, and a few high notes left hanging.
  tension: {
    prog: ['Bmadd9', 'Bmadd9', 'G/B', 'G/B', 'Em/B', 'Em/B', 'F#m7/B', 'F#m7/B'], last: 'F#m7/B', pad: { center: 61, level: 1.15 }, off: 0,
    bar(c) {
      const [a] = c.ch;
      for (let k = 0; k < 4; k++) bass(c.t + k * BEAT, 47, 0.5, k === 0 ? 0.8 : 0.58);
      bass(c.t, 35, 3.8, 0.32);
      [47, nearest(a, 54), nearest(a, 61)].forEach((m, k) => hrp(c.t + k * 0.5 * BEAT, m, 0.52 - 0.03 * k));
      if (c.i % 2 === 0) pno(c.t + 2 * BEAT, nearest(a, 73), 0.42);
      else { pno(c.t + 1.5 * BEAT, nearest(a, 78), 0.38); pno(c.t + 3 * BEAT, nearest(a, 69), 0.3); }
    },
  },
  // The rumours: a clock, a held F sharp that wants to fall to B and never
  // does, and a few notes of a tune that keeps breaking off.
  rumour: {
    prog: ['F#sus4', 'F#sus4', 'Bm/F#', 'Bm/F#', 'F#m7', 'F#m7', 'F#7sus4', 'F#7sus4'], last: 'F#7sus4', pad: { center: 66, level: 0.9 }, off: -2.5,
    bar(c) {
      const [a] = c.ch, u = c.i % 2, U = Math.floor(c.i / 2) % 4;
      for (let k = 0; k < 4; k++) tk(c.t + k * BEAT, k % 2 ? 'tock' : 'tick', k === 0 ? 1 : 0.75);
      if (u === 0) bass(c.t, 42, 7.5, 0.42);
      if (c.last) { pno(c.t + BEAT, midi('E5'), 0.44); return; }
      for (const [bt, m] of RUMOUR[U][u]) pno(c.t + bt * BEAT, m, 0.5);
      if (u === 1 && U % 2 === 1) cel(c.t + 3.5 * BEAT, nearest(a, 85), 0.3);
    },
  },
  // Reading the odds: counted out in pizzicato, a tidy tune, a quiet tock.
  ledger: {
    prog: ['D', 'G', 'D/F#', 'A', 'D', 'G', 'Em7', 'A'], last: ['Asus4', 'A'], alt: ['G', 'A'], pad: { center: 62, level: 0.7 }, off: -1,
    bar(c) {
      const [a, b] = c.ch;
      pz(c.t, bassOf(a, 43), 0.72); bass(c.t, bassOf(a), 1.3, 0.45);
      for (let k = 1; k < 4; k++) { const ch = k < 2 ? a : b; pz(c.t + k * BEAT, nearest(ch, 59), 0.42); pz(c.t + k * BEAT + 0.012, nearest(ch, 64), 0.42); }
      tk(c.t + BEAT, 'tock', 0.55); tk(c.t + 3 * BEAT, 'tock', 0.55);
      for (const [bt, m] of c.last ? turn(c) : LEDGER[c.p]) pno(c.t + bt * BEAT, m, 0.5);
    },
  },
  // The what-ifs: the harp runs in quavers, the bass leans forward.
  drive: {
    prog: ['Bm', 'G', 'D', 'A', 'Bm', 'G', 'D/F#', 'Asus4'], last: ['Asus4', 'A'], alt: ['G', 'A'], pad: { center: 62, level: 0.9 }, off: 1,
    bar(c) {
      const [a, b] = c.ch, r = bassOf(a);
      bass(c.t, r, 1.3, 0.64); bass(c.t + 1.5 * BEAT, r, 0.45, 0.46);
      bass(c.t + 2 * BEAT, a === b ? nearest(a, r + 7) : bassOf(b), 0.9, 0.56); bass(c.t + 3 * BEAT, a === b ? r : bassOf(b), 0.9, 0.5);
      for (let k = 0; k < 8; k++) { const T = tonesIn(k < 4 ? a : b, 54, 84); hrp(c.t + k * 0.5 * BEAT, T[Math.min([0, 1, 2, 3, 4, 3, 2, 1][k], T.length - 1)], k % 2 ? 0.36 : 0.46); }
      for (const bt of [1, 3]) voicing(bt < 2 ? a : b, 62).slice(0, 3).forEach((m) => pno(c.t + bt * BEAT, m, 0.26, { dur: 0.3 * BEAT }));
      for (const [bt, m] of c.last ? turn(c) : DRIVE[c.p]) { cel(c.t + bt * BEAT, m, 0.72); pno(c.t + bt * BEAT, m - 12, 0.3); }
    },
  },
  // The proven ground: warm and unhurried, and the motif comes home.
  resolve: {
    prog: ['D', 'G/D', 'Bm7', 'G', 'D/F#', 'Em7', ['Asus4', 'A'], 'D'], last: ['Asus4', 'A'], alt: ['G', 'A'], pad: { center: 62, level: 1.05 }, off: 0,
    bar(c) {
      const [a, b] = c.ch;
      bass(c.t, bassOf(a), a === b ? 3.7 : 1.8, 0.56);
      if (a !== b) bass(c.t + 2 * BEAT, bassOf(b), 1.8, 0.5);
      if (c.i % 2 === 0) roll(c.t, a, 50, 78, 0.44);
      for (let k = 0; k < 4; k++) { const T = tonesIn(k < 2 ? a : b, 50, 72); pno(c.t + k * BEAT, T[Math.min([0, 2, 3, 2][k], T.length - 1)], k === 0 ? 0.38 : 0.3, { dur: pedal(a, b, k) }); }
      for (const [bt, m] of c.last ? CADENCE : RESOLVE[c.p]) cel(c.t + bt * BEAT, m, 0.66);
    },
  },
  // The end card: subdominant, dominant, and home; then let it ring.
  end: {
    prog: (i, n) => (i === 0 && n > 1 ? ['G', 'A'] : 'D'), last: null, pad: { center: 62, level: 1 }, off: -1,
    bar(c) {
      const [a, b] = c.ch;
      if (a !== b) {
        bass(c.t, bassOf(a), 1.8, 0.55); bass(c.t + 2 * BEAT, bassOf(b), 1.8, 0.55);
        for (let k = 0; k < 4; k++) { const T = tonesIn(k < 2 ? a : b, 50, 72); pno(c.t + k * BEAT, T[Math.min([0, 2, 3, 2][k], T.length - 1)], 0.36, { dur: pedal(a, b, k) }); }
        for (const [bt, m] of LAST) cel(c.t + bt * BEAT, m, 0.74);
      } else if (!c.seg.home) {
        c.seg.home = true;
        bass(c.t, 38, 9, 0.6); pno(c.t, 50, 0.42); pno(c.t + 0.02, 57, 0.34);
        roll(c.t, a, 50, 86, 0.42, 0.07); cel(c.t, 86, 0.7);
        if (on('celesta')) bell(c.t, 62, G.cue * 0.4);
      }
    },
  },
};

// ---------------------------------------------------------------- the plan
// Mood changes, each moved to the nearest half bar. A mood's bars are counted
// from where it starts; if it has an odd number of half bars, its last bar is
// a short one.
const totalHalves = Math.ceil(TOTAL / HALF) + 2;
const changes = [];
for (const s of timeline.sheets || []) {
  changes.push([Number(s.start), s.mood]);
  for (const c of s.cues || []) if (c[1] === 'mood') changes.push([Number(s.start) + Number(c[0]), c[2]]);
}
changes.sort((a, b) => a[0] - b[0]);
const segs = [];
for (const [t, name] of changes) {
  const mood = MOODS[name] ? name : 'plain', h0 = segs.length ? Math.round(t / HALF) : 0, prev = segs[segs.length - 1];
  if (!(h0 < totalHalves)) continue;
  if (prev && h0 <= prev.h0) { prev.mood = mood; continue; }
  if (prev && prev.mood === mood) continue;
  segs.push({ mood, h0 });
}
if (!segs.length) segs.push({ mood: 'plain', h0: 0 });
segs.forEach((s, k) => { s.h1 = k + 1 < segs.length ? segs[k + 1].h0 : totalHalves; s.t0 = s.h0 * HALF; s.t1 = s.h1 * HALF; });

const chordAt = new Array(totalHalves);   // the chord of every half bar, for the cues
for (const seg of segs) {
  const M = MOODS[seg.mood], nh = seg.h1 - seg.h0, n = Math.ceil(nh / 2), final = seg === segs[segs.length - 1], bars = [], halves = [];
  for (let i = 0; i < n; i++) {
    let e = typeof M.prog === 'function' ? M.prog(i, n) : M.prog[i % M.prog.length];
    if (i === n - 1 && n > 1 && !final && M.last) e = M.alt && bars[i - 1][1].root === chord([M.last].flat().pop()).root ? M.alt : M.last;
    const pair = (Array.isArray(e) ? e : [e, e]).map(chord);
    bars.push(pair); halves.push(pair[0]); if (2 * i + 1 < nh) halves.push(pair[1]);
  }
  halves.forEach((ch, h) => { chordAt[seg.h0 + h] = ch; });
  // The pad holds one long chord for each run of the same harmony. It comes
  // in slowly at the start of a mood and lingers at the end, which is what
  // cross-fades one mood into the next.
  for (let h = 0; h < nh;) {
    let e = h + 1;
    while (e < nh && halves[e] === halves[h]) e++;
    padChord(seg.t0 + h * HALF, seg.t0 + e * HALF, voicing(halves[h], M.pad.center),
      { level: M.pad.level, shimmer: M.pad.shimmer || 0, attack: h === 0 ? 1.5 : 0.4, release: e === nh ? 2.8 : 0.7 });
    h = e;
  }
  CUT = final ? Infinity : seg.t1;
  for (let i = 0; i < n; i++) M.bar({ t: seg.t0 + i * BAR, i, n, p: i % 8, ch: bars[i], last: i === n - 1 && n > 1 && !final, final, seg });
}
CUT = Infinity;

// -------------------------------------------------------------------- cues
const chordNow = (t) => chordAt[clamp(Math.floor(t / HALF), 0, chordAt.length - 1)] || chord('D');
// A low sine that drops in pitch as it dies: the body of a thud.
function thump(t, f0, f1, tauF, tauA, gain, send = 0.1) {
  const i0 = Math.round(t * SR), n = Math.min(N - i0, Math.ceil(tauA * 7 * SR));
  if (i0 < 0 || n <= 0) return;
  let ph = 0;
  for (let k = 0; k < n; k++) {
    const tt = k / SR;
    ph += TAU * (f1 + (f0 - f1) * Math.exp(-tt / tauF)) / SR;
    const s = Math.sin(ph) * Math.exp(-tt / tauA) * Math.min(1, tt / 0.003) * (k > n - 200 ? (n - k) / 200 : 1) * gain;
    L[i0 + k] += s * 0.707; R[i0 + k] += s * 0.707; SEND[i0 + k] += s * send;
  }
}
// A short breath of low-passed noise.
function puff(t, cutoff, tau, gain, send = 0.08) {
  const i0 = Math.round(t * SR), n = Math.min(N - i0, Math.ceil(tau * 7 * SR));
  if (i0 < 0 || n <= 0) return;
  const a = 1 - Math.exp(-TAU * cutoff / SR);
  let y1 = 0, y2 = 0;
  for (let k = 0; k < n; k++) {
    y1 += a * (noise() * 2 - 1 - y1); y2 += a * (y1 - y2);
    const tt = k / SR, s = y2 * Math.exp(-tt / tau) * Math.min(1, tt / 0.002) * gain;
    L[i0 + k] += s * 0.707; R[i0 + k] += s * 0.707; SEND[i0 + k] += s * send;
  }
}
const CUES = {
  // ground giving way: a low thud, and a dry crackle after it
  crack(t) {
    thump(t, 95, 44, 0.05, 0.17, G.cue); thump(t, 240, 130, 0.02, 0.05, G.cue * 0.45); puff(t, 700, 0.03, G.cue * 0.5);
    for (let k = 0; k < 7; k++) modal(t + 0.012 + noise() * 0.17, [[1100 + noise() * 2300, 1, 0.002 + noise() * 0.004]], { gain: G.cue * (0.12 + 0.16 * noise()), pan: noise() * 0.8 - 0.4, send: 0.1, attack: 0.0003 });
  },
  thud(t) { thump(t, 72, 46, 0.06, 0.15, G.cue * 0.9); thump(t, 190, 110, 0.025, 0.06, G.cue * 0.4); puff(t, 260, 0.05, G.cue * 0.9); },
  // a rubber stamp: dry, short, no ring
  stamp(t) { thump(t, 150, 82, 0.025, 0.055, G.cue * 1.05, 0.04); puff(t, 1100, 0.016, G.cue, 0.04); },
  // two soft high bells, rising, from the chord of the moment
  chime(t) {
    const ch = chordNow(t), m = nearest(ch, 83), up = tonesIn(ch, m + 1, m + 9)[0] || m + 12;
    [m, up].forEach((p, k) => modal(t + k * 0.09, [[hz(p), 1, 1.5], [hz(p) * 2.76, 0.28, 0.6], [hz(p) * 5.4, 0.1, 0.22]], { gain: G.cue * 0.26 * (k ? 0.85 : 1), pan: 0.2 - 0.3 * k, send: 0.5, attack: 0.002 }));
  },
  // a deeper bell on the root, with its fifth: something sealed, proved
  bell(t) {
    const ch = chordNow(t), m = ch.root + 12 * Math.round((57 - ch.root) / 12);
    bell(t, m, G.cue * 0.43); bell(t + 0.01, m + 7, G.cue * 0.14, { pan: 0.2 });
  },
  // one beat of the clock, a little louder than the clock in the music
  tick(t) { modal(t, [[2250, 1, 0.006], [3350, 0.5, 0.004], [1120, 0.4, 0.009]], { gain: G.tick * 1.6, pan: 0.06, send: 0.18, attack: 0.0004 }); },
  // a short swell on the root and fifth
  rise(t) {
    const ch = chordNow(t), m = ch.root + 12 * Math.round((62 - ch.root) / 12);
    for (const [p, g] of [[m, 1], [m + 7, 0.7], [m + 12, 0.45]]) voice(PAD_WT, t, t + 0.75, hz(p), { gain: G.cue * 0.4 * g, pan: 0, send: 0.4, attack: 0.72, release: 0.6, ph0: noise() });
  },
  // four notes down the chord on the music box
  fall(t) {
    const T = tonesIn(chordNow(t), 66, 90).slice(-4).reverse();
    T.forEach((p, k) => modal(t + k * 0.11, [[hz(p), 1, 0.9], [hz(p) * 2, 0.2, 0.45]], { gain: G.cue * 0.26 * (1 - 0.12 * k), pan: 0.25 - 0.12 * k, send: 0.42, attack: 0.002 }));
  },
};
if (on('cues')) {
  for (const s of timeline.sheets || []) for (const c of s.cues || []) {
    const t = Number(s.start) + Number(c[0]);
    if (CUES[c[1]] && t >= 0 && t < TOTAL) CUES[c[1]](t);
  }
}

// -------------------------------------------------------------------- room
// One reverb for everything (Schroeder's design as tuned in Freeverb: eight
// damped combs in parallel, then four allpasses, per side). The lows are kept
// out of it and its top is rolled off, so it warms without clouding.
function room() {
  const k = SR / 44100, combN = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617], apN = [556, 441, 341, 225];
  const fb = 0.89, damp = 0.4, mk = (base, off) => base.map((n) => new Float32Array(Math.round((n + off) * k)));
  const cb = [mk(combN, 0), mk(combN, 23)], ab = [mk(apN, 0), mk(apN, 23)];
  const ci = [new Int32Array(8), new Int32Array(8)], ai = [new Int32Array(4), new Int32Array(4)], cs = [new Float64Array(8), new Float64Array(8)];
  const pre = Math.round(0.02 * SR), hpA = Math.exp(-TAU * 160 / SR), lpA = 1 - Math.exp(-TAU * 5200 / SR), out = [L, R], lp = [0, 0];
  let hpX = 0, hpY = 0;
  for (let i = 0; i < N; i++) {
    const x = i >= pre ? SEND[i - pre] : 0;
    hpY = hpA * (hpY + x - hpX); hpX = x;
    const inp = hpY * 0.015;
    for (let c = 0; c < 2; c++) {
      const bufs = cb[c], idx = ci[c], st = cs[c], aps = ab[c], ax = ai[c];
      let y = 0;
      for (let j = 0; j < 8; j++) { const b = bufs[j], p = idx[j], v = b[p]; st[j] = v * (1 - damp) + st[j] * damp; b[p] = inp + st[j] * fb; idx[j] = p + 1 === b.length ? 0 : p + 1; y += v; }
      for (let j = 0; j < 4; j++) { const b = aps[j], p = ax[j], v = b[p]; b[p] = y + v * 0.5; y = v - y; ax[j] = p + 1 === b.length ? 0 : p + 1; }
      lp[c] += lpA * (y - lp[c]);
      out[c][i] = (WET_ONLY ? 0 : out[c][i]) + lp[c] * G.wet;
    }
  }
}
if (on('room')) room();

// ------------------------------------------------------------------ master
// Loudness as broadcasters measure it (ITU-R BS.1770): K-weighting, energy in
// tenth-of-a-second hops, 400 ms blocks, an absolute and a relative gate.
const HOP = SR / 10;
function hopEnergy() {
  const nh = Math.floor(N / HOP), E = new Float64Array(nh);
  for (const x of [L, R]) {
    let a1 = 0, a2 = 0, b1 = 0, b2 = 0;
    for (let h = 0; h < nh; h++) {
      let s = 0;
      for (let i = h * HOP, e = i + HOP; i < e; i++) {
        const v = x[i];
        const y = 1.53512485958697 * v + a1; a1 = -2.69169618940638 * v + 1.69065929318241 * y + a2; a2 = 1.19839281085285 * v - 0.73248077421585 * y;
        const z = y + b1; b1 = -2 * y + 1.99004745483398 * z + b2; b2 = y - 0.99007225036621 * z;
        s += z * z;
      }
      E[h] += s / HOP;
    }
  }
  return E;
}
const lufs = (e) => -0.691 + 10 * Math.log10(Math.max(e, 1e-12));
const mean = (a) => a.reduce((x, y) => x + y, 0) / a.length;
function integrated(E) {
  const blocks = [];
  for (let h = 0; h + 4 <= E.length; h++) blocks.push((E[h] + E[h + 1] + E[h + 2] + E[h + 3]) / 4);
  const loud = blocks.filter((b) => lufs(b) > -70);
  if (!loud.length) return -Infinity;
  const gate = lufs(mean(loud)) - 10;
  return lufs(mean(loud.filter((b) => lufs(b) > gate)));
}
function scale(g) { for (let i = 0; i < N; i++) { L[i] *= g; R[i] *= g; } }
// Each mood is brought to its own place around the average, so that no sheet
// sounds as if the music had stopped and none jumps out. The gain moves from
// one mood's level to the next over a couple of seconds around the bar line.
function level() {
  const E = hopEnergy(), raw = segs.map((s) => {
    const h0 = Math.ceil((s.t0 + BAR) * 10), h1 = Math.min(E.length, Math.floor(Math.min(s.t1, TOTAL - 3) * 10));
    if (h1 - h0 < 20) return null;
    let m = 0; for (let h = h0; h < h1; h++) m += E[h];
    return { want: MOODS[s.mood].off || 0, is: lufs(m / (h1 - h0)), w: h1 - h0 };
  });
  const known = raw.filter(Boolean);
  if (!known.length) return;
  const base = known.reduce((a, r) => a + (r.is - r.want) * r.w, 0) / known.reduce((a, r) => a + r.w, 0);
  const gdb = raw.map((r) => (r ? clamp(base + r.want - r.is, -7, 7) : 0));
  if (process.env.SCORE_DEBUG) segs.forEach((s, k) => console.log(`  ${s.mood.padEnd(8)} ${s.t0.toFixed(2).padStart(7)} s, ${(s.h1 - s.h0) / 2} bars  ${raw[k] ? raw[k].is.toFixed(1) : '   -'} LUFS  ${gdb[k] >= 0 ? '+' : ''}${gdb[k].toFixed(1)} dB`));
  const W = 2.4 * SR;
  let k = 0;
  for (let i = 0; i < N; i++) {
    while (k + 1 < segs.length && i >= segs[k + 1].t0 * SR + W / 2) k++;
    let db = gdb[k];
    if (k + 1 < segs.length) { const u = (i - (segs[k + 1].t0 * SR - W / 2)) / W; if (u > 0) db += (gdb[k + 1] - gdb[k]) * (0.5 - 0.5 * Math.cos(Math.PI * clamp(u))); }
    const g = Math.pow(10, db / 20); L[i] *= g; R[i] *= g;
  }
}
// A limiter that looks 5 ms ahead: the gain is already down when a peak
// arrives, and recovers slowly. It only catches the odd stacked attack.
function limit() {
  let top = 0;
  for (let i = 0; i < N; i++) top = Math.max(top, Math.abs(L[i]), Math.abs(R[i]));
  if (top <= CEILING) return 0;
  const LA = Math.round(0.005 * SR), need = new Float32Array(N), q = new Int32Array(N);
  for (let i = 0; i < N; i++) { const p = Math.max(Math.abs(L[i]), Math.abs(R[i])); need[i] = p > CEILING ? CEILING / p : 1; }
  // the least gain needed over the next LA samples (a sliding minimum)
  const ahead = new Float32Array(N);
  let head = 0, tail = 0;
  for (let i = N - 1; i >= 0; i--) {
    while (tail > head && need[q[tail - 1]] >= need[i]) tail--;
    q[tail++] = i;
    while (q[head] > i + LA) head++;
    ahead[i] = need[q[head]];
  }
  // smoothed over the same span, so it gets there without a corner
  let sum = 0, env = 1, hits = 0;
  const rel = 1 - Math.exp(-1 / (0.12 * SR));
  for (let i = 0; i < N; i++) {
    sum += ahead[i]; if (i >= LA) sum -= ahead[i - LA];
    const s = Math.min(ahead[i], sum / Math.min(i + 1, LA));
    env = s < env ? s : env + (s - env) * rel;
    if (env < 0.999) hits++;
    L[i] *= env; R[i] *= env;
  }
  return hits / N;
}

// remove anything below hearing, then level, fade, set the loudness, and limit
for (const x of [L, R]) { const a = Math.exp(-TAU * 28 / SR); let px = 0, py = 0; for (let i = 0; i < N; i++) { const v = x[i]; py = a * (py + v - px); px = v; x[i] = py; } }
let limited = 0;
if (!SOLO.length) {
  level();
  const nIn = Math.min(N, SR), nOut = Math.min(N, 3 * SR);
  for (let i = 0; i < nIn; i++) { const g = 0.5 - 0.5 * Math.cos(Math.PI * i / nIn); L[i] *= g; R[i] *= g; }
  for (let i = 0; i < nOut; i++) { const g = 0.5 - 0.5 * Math.cos(Math.PI * i / nOut); L[N - 1 - i] *= g; R[N - 1 - i] *= g; }
  for (let pass = 0; pass < 3; pass++) {
    const now = integrated(hopEnergy());
    if (!isFinite(now) || Math.abs(TARGET_LUFS - now) < 0.05) break;
    scale(Math.pow(10, (TARGET_LUFS - now) / 20));
    limited = Math.max(limited, limit());
  }
}

// ------------------------------------------------------------------ output
let peak = 0;
for (let i = 0; i < N; i++) peak = Math.max(peak, Math.abs(L[i]), Math.abs(R[i]));
const dither = rng(99), buf = Buffer.alloc(44 + N * 4);
buf.write('RIFF', 0); buf.writeUInt32LE(36 + N * 4, 4); buf.write('WAVEfmt ', 8); buf.writeUInt32LE(16, 16);
buf.writeUInt16LE(1, 20); buf.writeUInt16LE(2, 22); buf.writeUInt32LE(SR, 24); buf.writeUInt32LE(SR * 4, 28);
buf.writeUInt16LE(4, 32); buf.writeUInt16LE(16, 34); buf.write('data', 36); buf.writeUInt32LE(N * 4, 40);
for (let i = 0, o = 44; i < N; i++, o += 4) {
  // triangular dither, so the long fade ends in hiss too quiet to hear rather than in grit
  buf.writeInt16LE(clamp(Math.round(L[i] * 32767 + dither() - dither()), -32768, 32767), o);
  buf.writeInt16LE(clamp(Math.round(R[i] * 32767 + dither() - dither()), -32768, 32767), o + 2);
}
fs.writeFileSync(outPath, buf);
console.log(`${outPath}: ${TOTAL.toFixed(1)} s, ${segs.length} mood${segs.length === 1 ? '' : 's'} at ${BPM} bpm, ` +
  `${integrated(hopEnergy()).toFixed(1)} LUFS, peak ${(20 * Math.log10(Math.max(peak, 1e-9))).toFixed(1)} dBFS, ` +
  `limiter touched ${(limited * 100).toFixed(2)}% of it, ${((Date.now() - started) / 1000).toFixed(1)} s to make`);
