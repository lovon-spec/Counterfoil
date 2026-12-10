'use strict';
// Film kit for the survey film, "What the locks stand on". Loaded after
// ../engine.js with window.PLATE = { H: 540, FPS: 30 }. It adds the sheet frame
// and captions, a 2D camera for the cross-section, the claim stamps, and the
// props that more than one sheet uses. Every sheet is a pure function of time.

// ----------------------------------------------------------------- layout
// The scene is kept inside the stage: the title block is above, the caption below.
const STAGE = { x0: 16, y0: 84, x1: W - 16, y1: 470 };
const SCX = W / 2, SCY = (STAGE.y0 + STAGE.y1) / 2;
const DATELINE = 'DECEMBER 2026';

// Group opacity: draw fn at full strength into a scratch layer, then lay the
// layer down at alpha, so overlapping shapes fade as one piece.
const LAYER = document.createElement('canvas');
LAYER.width = W * SS; LAYER.height = H * SS;
function withLayer(alpha, fn) {
  if (alpha <= 0) return;
  if (alpha >= 1) { fn(); return; }
  const main = ctx, lc = LAYER.getContext('2d');
  lc.setTransform(1, 0, 0, 1, 0, 0); lc.clearRect(0, 0, LAYER.width, LAYER.height);
  lc.setTransform(main.getTransform()); lc.globalAlpha = 1;
  ctx = lc;
  try { fn(); } finally { ctx = main; }
  main.save(); main.setTransform(1, 0, 0, 1, 0, 0); main.globalAlpha *= alpha; main.drawImage(LAYER, 0, 0); main.restore();
}

// ----------------------------------------------------------------- camera
// A camera is { x, y, z }: the world point at the centre of the stage, and the
// zoom. keys = [{ t, x, y, z, from }]; the move into a key starts at `from`
// (default: the previous key's t) and ends at t. Zoom moves geometrically.
let CAMZ = 1;
function camAt(t, keys) {
  let c = keys[0];
  if (t <= c.t) return { x: c.x, y: c.y, z: c.z };
  for (let i = 1; i < keys.length; i++) {
    const a = keys[i - 1], b = keys[i];
    if (t >= b.t) { c = b; continue; }
    const k = eio(seg(t, b.from ?? a.t, b.t));
    return { x: lerp(a.x, b.x, k), y: lerp(a.y, b.y, k), z: a.z * Math.pow(b.z / a.z, k) };
  }
  return { x: c.x, y: c.y, z: c.z };
}
function inWorld(c, fn) {
  ctx.save();
  ctx.translate(SCX, SCY); ctx.scale(c.z, c.z); ctx.translate(-c.x, -c.y);
  const z0 = CAMZ; CAMZ = c.z;
  try { fn(); } finally { CAMZ = z0; ctx.restore(); }
}
const toScreen = (c, x, y) => [SCX + (x - c.x) * c.z, SCY + (y - c.y) * c.z];
// n screen pixels, in world units: hairlines keep their weight at any zoom.
const px = (n) => n / CAMZ;
// A font size, in world units, for a label that is `base` px at zoom 1 but is
// never smaller than `min` or larger than `max` on screen.
const fs = (base, min = 9.5, max = 40) => clamp(base * CAMZ, min, max) / CAMZ;
// 0 below zoom a, 1 above zoom b: labels come and go with the level of detail.
const lod = (a, b) => seg(CAMZ, a, b);

// ------------------------------------------------------------------- text
function wrapText(s, font, maxW) {
  const lines = []; let cur = '';
  for (const w of s.split(' ')) {
    const test = cur ? cur + ' ' + w : w;
    if (cur && textW(test, font) > maxW) { lines.push(cur); cur = w; } else cur = test;
  }
  if (cur) lines.push(cur);
  return lines;
}
// One line if it fits, else the most even split into two.
function balance(s, font, maxW) {
  if (textW(s, font) <= maxW) return [s];
  const words = s.split(' '); let best = null;
  for (let i = 1; i < words.length; i++) {
    const a = words.slice(0, i).join(' '), b = words.slice(i).join(' ');
    const wa = textW(a, font), wb = textW(b, font);
    if (wa > maxW || wb > maxW) continue;
    const d = Math.abs(wa - wb);
    if (!best || d < best[0]) best = [d, a, b];
  }
  return best ? [best[1], best[2]] : wrapText(s, font, maxW);
}
// Lines of text in a block; returns the height used.
function para(lines, x, y, font, color, lh, align = 'left') {
  lines.forEach((l, i) => text(l, x, y + i * lh, font, color, align));
  return lines.length * lh;
}

// ------------------------------------------------------------ sheet frame
const SHEET_ROMAN = ['', 'I', 'II', 'III', 'IV', 'V', 'VI', 'VII', 'VIII', 'IX', 'X'];
function frameLines() {
  ctx.strokeStyle = ink(0.4); ctx.lineWidth = 0.7; ctx.strokeRect(9.5, 9.5, W - 19, H - 19);
  ctx.strokeStyle = ink(0.85); ctx.lineWidth = 1.6; ctx.strokeRect(14, 14, W - 28, H - 28);
  for (const [x, y] of [[14, 14], [W - 14, 14], [14, H - 14], [W - 14, H - 14]]) { circle(x, y, 7.5, C.paper, ink(0.85), 1.2); guilloche(x, y, 5.5, ink(0.6)); }
}
// Paper laid over the edges of the stage, so the scene fades out under the
// title block and the caption instead of running into them.
function stageEdges() {
  const band = (y0, y1, up) => {
    const g = ctx.createLinearGradient(0, y0, 0, y1);
    g.addColorStop(0, css(C.paper, up ? 1 : 0)); g.addColorStop(1, css(C.paper, up ? 0 : 1));
    ctx.fillStyle = g; ctx.fillRect(15, y0, W - 30, y1 - y0);
  };
  ctx.fillStyle = C.paper; ctx.fillRect(15, 15, W - 30, STAGE.y0 - 22 - 15);
  band(STAGE.y0 - 22, STAGE.y0 - 2, true);
  band(STAGE.y1 + 2, STAGE.y1 + 20, false);
  ctx.fillStyle = C.paper; ctx.fillRect(15, STAGE.y1 + 20, W - 30, H - 15 - STAGE.y1 - 20);
}
function captionAt(caps, t, dur) {
  let cur = 0; caps.forEach(([s], i) => { if (t >= s) cur = i; });
  const [s, msg] = caps[cur];
  const next = cur + 1 < caps.length ? caps[cur + 1][0] : dur + 9;
  return { cur, msg, a: Math.min(seg(t, s, s + 0.35), 1 - seg(t, next - 0.3, next)) };
}
function sheetChrome(meta, t) {
  if (meta.edges !== false) stageEdges();
  frameLines();
  // title block
  text(`A SURVEY OF CRYPTOGRAPHY  ·  SHEET ${SHEET_ROMAN[meta.sheet]}`, 36, 38, `500 10.5px ${FONT.didot}`, ink(0.62), 'left', 'middle', 3);
  text(meta.title, 35, 62, `italic 24px ${FONT.serif}`, C.ink, 'left');
  const dw = textW(DATELINE, `500 10.5px ${FONT.didot}`, 3);
  text(DATELINE, W - 33 - dw, 38, `500 10.5px ${FONT.didot}`, ink(0.5), 'left', 'middle', 3);
  // progress: one dot per caption
  const caps = meta.captions, { cur, msg, a } = captionAt(caps, t, meta.dur);
  for (let i = 0; i < caps.length; i++) {
    const x = W - 38 - (caps.length - 1 - i) * 11, y = 58;
    if (i === cur) circle(x, y, 3.4, C.ink); else circle(x, y, 2.6, i < cur ? ink(0.5) : null, i < cur ? null : ink(0.32), 0.9);
  }
  // caption: a numbered line, or two
  withAlpha(a, () => {
    const f = `19.5px ${FONT.serif}`, lines = balance(msg, f, W - 150);
    const tw = Math.max(...lines.map((l) => textW(l, f))), x0 = W / 2 - (tw + 32) / 2;
    const y0 = lines.length === 1 ? H - 39 : H - 51;
    circle(x0 + 10, y0 - 1, 10.5, C.ink); text(String(cur + 1), x0 + 10, y0 - 0.5, `700 11px ${FONT.sans}`, C.paper, 'center');
    lines.forEach((l, i) => text(l, x0 + 32, y0 + i * 24, f, C.ink));
  });
}

// ----------------------------------------------------------------- runner
// sheet = { sheet, title, captions: [[t, text]...], dur, scene(t), cues, mood }
// cues are [[t, kind]...] for the score: 'crack', 'thud', 'stamp', 'chime'.
function runSheet(sheet) {
  const chrome = sheet.chrome || sheetChrome;
  const frame = (t) => {
    ctx = cv.getContext('2d'); ctx.setTransform(SS, 0, 0, SS, 0, 0);
    ctx.globalAlpha = 1; ctx.fillStyle = C.paper; ctx.fillRect(0, 0, W, H);
    ctx.save(); ctx.beginPath(); ctx.rect(15, 15, W - 30, H - 30); ctx.clip();
    sheet.scene(t);
    shadowOff(); ctx.globalAlpha = 1;
    ctx.restore();
    ctx.save(); ctx.beginPath(); ctx.rect(15, 15, W - 30, H - 30); ctx.clip();
    if (sheet.edges !== false && chrome !== sheetChrome) stageEdges();
    ctx.restore();
    chrome(sheet, t);
  };
  window.FPS = FPS;
  window.frameCount = Math.round(sheet.dur * FPS);
  window.renderAt = frame;
  window.frameData = (i, type) => { frame(i / FPS); return cv.toDataURL(type || 'image/png', 0.95); };
  window.sheetMeta = { sheet: sheet.sheet, title: sheet.title, dur: sheet.dur, mood: sheet.mood || 'plain', captions: sheet.captions, cues: sheet.cues || [] };
  if (location.search.includes('render')) return;
  // In a browser: plays in a loop; ?t=12.5 holds one moment.
  const hold = new URLSearchParams(location.search).get('t');
  if (hold !== null) { frame(Number(hold)); return; }
  const t0 = performance.now();
  const tick = () => { frame(((performance.now() - t0) / 1000) % sheet.dur); requestAnimationFrame(tick); };
  requestAnimationFrame(tick);
}

// ----------------------------------------------------------------- stamps
// Every claim in the film carries one of these, so that what is proved, what
// is published, what experts expect and what is only rumour never blur.
const STAMPS = {
  proven: ['PROVEN', C.green],
  published: ['PUBLISHED', C.indigo],
  paper: ['ON PAPER ONLY', C.indigo, [5, 3]],
  official: ['OFFICIAL', C.navy],
  confirmed: ['CONFIRMED · METHODS WITHHELD', C.navy],
  consensus: ['EXPERT CONSENSUS', C.teal],
  review: ['EXPERT REVIEW', C.teal],
  reported: ['REPORTED · UNNAMED SOURCES', '#A77A1E', [5, 3]],
  unverified: ['UNVERIFIED', C.vermilion, [5, 3]],
  denied: ['DENIED', '#5B5F68'],
  deleted: ['POST DELETED', '#5B5F68', [5, 3]],
  withdrawn: ['STRUCK OUT BY ITS AUTHOR', '#5B5F68', [5, 3]],
  reading: ['OUR READING', '#A77A1E'],
  whatif: ['WHAT IF', '#5B5F68', [5, 3]],
  broken: ['BROKEN', C.vermilion],
};
// k in [0, 1] lands the stamp: it arrives large and settles.
function claimStamp(x, y, kind, o = {}) {
  const { k = 1, angle = -0.09, size = 11.5, alpha = 1, label } = o;
  if (k <= 0 || alpha <= 0) return;
  const [name, color, dash] = STAMPS[kind];
  const s = label || name, sc = lerp(1.7, 1, eout(clamp(k)));
  ctx.save(); ctx.translate(x, y); ctx.rotate(angle); ctx.scale(sc, sc); ctx.globalAlpha *= alpha * clamp(k * 2.2);
  const f = `800 ${size}px ${FONT.sans}`, w = textW(s, f, size * 0.22) + size * 1.5, h = size * 1.9;
  rr(-w / 2, -h / 2, w, h, 4); ctx.fillStyle = 'rgba(251,246,234,0.93)'; ctx.fill();
  ctx.strokeStyle = color; ctx.lineWidth = 2.2; if (dash) ctx.setLineDash(dash); ctx.stroke(); ctx.setLineDash([]);
  rr(-w / 2 + 3.2, -h / 2 + 3.2, w - 6.4, h - 6.4, 2.4); ctx.lineWidth = 0.8; ctx.stroke();
  text(s, size * 0.11, 0.8, f, color, 'center', 'middle', size * 0.22);
  ctx.restore();
}

// ------------------------------------------------------------- small marks
function tinyLock(x, y, s, color, open = 0) {
  ctx.save(); ctx.translate(x, y); ctx.scale(s, s);
  ctx.lineWidth = 2; ctx.strokeStyle = '#7E878C'; ctx.lineCap = 'butt';
  ctx.save(); ctx.translate(3.5, -1 - 2.5 * open); ctx.rotate(-0.9 * open);
  ctx.beginPath(); ctx.moveTo(-7, 1); ctx.lineTo(-7, -3); ctx.arc(-3.5, -3, 3.5, Math.PI, 0); ctx.lineTo(0, 1); ctx.stroke(); ctx.restore();
  fillRR(-6, -1.5, 12, 9, 1.5, color, ink(0.5), 0.6);
  circle(0, 2.6, 1.3, 'rgba(29,39,56,0.8)');
  ctx.restore();
}
// A fingerprint whorl, for hashes.
function whorl(x, y, s, color) {
  ctx.save(); ctx.translate(x, y); ctx.scale(s, s); ctx.strokeStyle = color; ctx.lineWidth = 1.1; ctx.lineCap = 'round';
  for (let i = 0; i < 4; i++) { const r = 2 + i * 2.1; ctx.beginPath(); ctx.arc(0, 1 + i * 0.5, r, Math.PI * (1.08 - i * 0.02), Math.PI * (1.92 + i * 0.02)); ctx.stroke(); }
  for (let i = 1; i < 4; i++) { const r = 2 + i * 2.1; line(-r, 1.6 + i * 0.5, -r, 5.6 - i * 0.3, color, 1.1); line(r, 1.6 + i * 0.5, r, 5.2 - i * 0.6, color, 1.1); }
  line(0, 1.5, 0, 5.5, color, 1.1);
  ctx.restore();
}
// A jagged line that grows with k; pts come from crackLine().
function crackLine(seed, x, y, len, ang, o = {}) {
  const { step = 9, wander = 0.75, branch = 0.22 } = o;
  const r = rng(seed), main = [[x, y]], twigs = [];
  let a = ang, cx = x, cy = y;
  const n = Math.max(2, Math.round(len / step));
  for (let i = 0; i < n; i++) {
    a = ang + (r() - 0.5) * 2 * wander; const l = step * (0.6 + r() * 0.8);
    cx += Math.cos(a) * l; cy += Math.sin(a) * l; main.push([cx, cy]);
    if (r() < branch && i > 0 && i < n - 1) {
      const ta = a + (r() < 0.5 ? -1 : 1) * (0.6 + r() * 0.5), tl = step * (1 + r() * 1.6);
      twigs.push([i + 1, [cx + Math.cos(ta) * tl * 0.5, cy + Math.sin(ta) * tl * 0.5], [cx + Math.cos(ta + (r() - 0.5)) * tl, cy + Math.sin(ta + (r() - 0.5)) * tl]]);
    }
  }
  return { main, twigs };
}
function drawCrack(c, k, color = 'rgba(29,39,56,0.9)', lw = 1.3) {
  if (k <= 0) return;
  const n = c.main.length - 1, f = clamp(k) * n, full = Math.floor(f);
  ctx.save(); ctx.strokeStyle = color; ctx.lineWidth = lw; ctx.lineCap = 'round'; ctx.lineJoin = 'round';
  ctx.beginPath(); ctx.moveTo(c.main[0][0], c.main[0][1]);
  for (let i = 1; i <= full; i++) ctx.lineTo(c.main[i][0], c.main[i][1]);
  if (full < n) { const p = c.main[full], q = c.main[full + 1], u = f - full; ctx.lineTo(lerp(p[0], q[0], u), lerp(p[1], q[1], u)); }
  ctx.stroke();
  ctx.lineWidth = lw * 0.7;
  for (const [at, p, q] of c.twigs) if (at <= full) { const m = c.main[at]; ctx.beginPath(); ctx.moveTo(m[0], m[1]); ctx.lineTo(p[0], p[1]); ctx.lineTo(q[0], q[1]); ctx.stroke(); }
  ctx.restore();
}
function hashCode(s) { let h = 7; for (const ch of s) h = (h * 31 + ch.charCodeAt(0)) | 0; return Math.abs(h) + 1; }

// ------------------------------------------------------------- the solver
// The brass clockwork automaton of Plate I: feet at (x, y), 163 units tall.
// It stands for whoever, or whatever, finds the shortcut. Arms are two links;
// angle 0 hangs straight down.
const SH = [27, -100], L1 = 23, L2 = 28;
const armDir = (a) => [-Math.sin(a), Math.cos(a)];
function handAt(side, [a1, a2]) {
  const u = armDir(a1), v = armDir(a1 + a2);
  return [side * SH[0] + u[0] * L1 + v[0] * L2, SH[1] + u[1] * L1 + v[1] * L2];
}
function solver(x, y, s, o = {}) {
  const { armL = [0.12, -0.05], armR = [-0.12, 0.05], step = 0, key = 0, gearA = 0, head = 0, look = 0, lookUp = 0, flip = false, alpha = 1 } = o;
  const Bm = C.brass, Bd = css(shade(C.brass, 0.78)), Bdd = css(shade(C.brass, 0.58)), Bl = css(shade(C.brass, 1.25));
  const iron = '#3C3429';
  ctx.save(); ctx.globalAlpha *= alpha; ctx.translate(x, y); ctx.scale(flip ? -s : s, s);
  shadowOn(2, 3, 0.18);
  for (const k of [0, 1]) {
    const side = k ? 1 : -1, lift = Math.max(0, Math.sin(step + k * Math.PI)) * 6;
    fillRR(side * 9 - 3.5, -56, 7, 50 - lift, 3, Bd);
    fillRR(side * 9 - 9, -8 - lift, 18, 8, 3, iron);
  }
  fillRR(-15, -60, 30, 8, 3, iron);
  fillRR(-24, -108, 48, 52, 12, Bm);
  shadowOff();
  fillRR(-24, -100, 48, 5, 0, Bd); fillRR(-24, -67, 48, 5, 0, Bd);
  for (const rx of [-17, -8.5, 0, 8.5, 17]) { circle(rx, -97.5, 1.2, Bdd); circle(rx, -64.5, 1.2, Bdd); }
  fillRR(-24, -108, 48, 52, 12, null, ink(0.55), 0.9);
  circle(0, -81, 11, C.card, ink(0.55), 1);
  gear(0, -81, 6.2, 8, gearA, Bl);
  circle(0, -81, 11, null, Bdd, 2);
  fillRR(-5, -116, 10, 9, 2, iron);
  ctx.save(); ctx.translate(0, -112); ctx.rotate(head); ctx.translate(0, 112);
  const c = Math.cos(key);
  fillRR(-2, -151, 4, 10, 1, Bdd);
  for (const sgn of [-1, 1]) {
    ctx.beginPath(); ctx.ellipse(sgn * 6.5 * c, -157, 6.5 * Math.abs(c) + 0.8, 5, 0, 0, TAU);
    ctx.fillStyle = Bm; ctx.fill(); ctx.strokeStyle = ink(0.55); ctx.lineWidth = 0.8; ctx.stroke();
  }
  circle(0, -157, 2, Bdd);
  shadowOn(1.5, 2, 0.16); fillRR(-18, -142, 36, 29, 8, Bm); shadowOff();
  fillRR(-18, -142, 36, 29, 8, null, ink(0.55), 0.9);
  circle(-19.5, -128, 3, Bd, ink(0.5), 0.6); circle(19.5, -128, 3, Bd, ink(0.5), 0.6);
  for (const ex of [-8, 8]) { circle(ex, -130, 5.6, '#F4E6BC', ink(0.6), 1); circle(ex + look * 1.8, -130 - lookUp * 1.8, 2.2, iron); }
  for (const gx of [-5, 0, 5]) line(gx, -122, gx, -117.5, ink(0.5), 1.3);
  ctx.restore();
  const arm = (side, [a1, a2]) => {
    ctx.save(); ctx.translate(side * SH[0], SH[1]); ctx.rotate(a1);
    shadowOn(1.5, 2, 0.16);
    fillRR(-3.5, 0, 7, L1 + 2, 3, Bd);
    ctx.translate(0, L1); ctx.rotate(a2);
    fillRR(-3.5, 0, 7, 22, 3, Bd);
    shadowOff();
    circle(0, 0, 4.2, Bm, ink(0.45), 0.7);
    ctx.translate(0, 23);
    line(-1.6, 0, -4, 6.5, iron, 2.2); line(1.6, 0, 4, 6.5, iron, 2.2);
    circle(0, 0, 3.4, iron);
    ctx.restore();
    circle(side * SH[0], SH[1], 5.6, Bm, ink(0.5), 0.8);
  };
  arm(-1, armL); arm(1, armR);
  ctx.restore();
}
// Lazy tongs from a hand at p toward q, extended by ext in [0, 1].
function tongs(px0, py0, qx, qy, ext, n = 5) {
  if (ext <= 0.02) return;
  const L = Math.max(10, Math.hypot(qx - px0, qy - py0) - 4), ang = Math.atan2(qy - py0, qx - px0);
  const bar = (L / n) * 1.12, c = (L * ext) / n, h = Math.sqrt(Math.max(0, bar * bar - c * c)) / 2;
  const col = css(shade(C.brass, 0.62));
  ctx.save(); ctx.translate(px0, py0); ctx.rotate(ang);
  shadowOn(1, 1.5, 0.18);
  ctx.strokeStyle = col; ctx.lineWidth = 1.7; ctx.lineCap = 'round'; ctx.lineJoin = 'round';
  for (const sg of [-1, 1]) {
    ctx.beginPath(); ctx.moveTo(0, 0);
    for (let i = 0; i <= n; i++) ctx.lineTo(i * c, (i % 2 ? -1 : 1) * sg * h);
    ctx.lineTo(n * c + 4, 0); ctx.stroke();
  }
  shadowOff();
  for (let i = 0; i <= n; i++) { circle(i * c, h, 1.3, C.ink); circle(i * c, -h, 1.3, C.ink); if (i < n) circle((i + 0.5) * c, 0, 1.3, C.ink); }
  circle(n * c + 4, 0, 2, C.ink);
  ctx.restore();
}
function spinAngle(t, rate, a, b) {
  if (t <= a) return rate * t;
  const u = Math.min(t, b) - a, L = b - a;
  return rate * a + rate * (u - (u * u) / (2 * L));
}
const blend2 = (p, q, k) => [lerp(p[0], q[0], k), lerp(p[1], q[1], k)];

// ------------------------------------------------------- the quantum machine
// A dilution refrigerator, the brass "chandelier" a quantum computer hangs in:
// top plate at (x, y), about 130 units tall at s = 1.
function fridge(x, y, s, o = {}) {
  const { glow = 0.6, sway = 0, cable = 80, alpha = 1 } = o;
  if (alpha <= 0) return;
  const B = C.brass, Bd = css(shade(C.brass, 0.7));
  const tiers = [[0, 46], [27, 40], [51, 33], [73, 26], [93, 19], [110, 13]];
  ctx.save(); ctx.globalAlpha *= alpha; ctx.translate(x, y - cable * s); ctx.rotate(sway); ctx.translate(0, cable * s); ctx.scale(s, s);
  line(-14, -cable, -14, 0, ink(0.5), 1.2); line(14, -cable, 14, 0, ink(0.5), 1.2);
  for (let i = 0; i < tiers.length - 1; i++) {
    const [y0] = tiers[i], [y1, w1] = tiers[i + 1];
    for (const k of [-0.82, -0.3, 0.3, 0.82]) line(k * w1, y0 + 3, k * w1, y1, Bd, 1.4);
    ctx.strokeStyle = css(C.gold, 0.95); ctx.lineWidth = 0.9;
    for (const k of [-0.56, 0, 0.56]) {
      ctx.beginPath();
      for (let u = 0; u <= 1.001; u += 0.05) { const yy = lerp(y0 + 3, y1, u), xx = k * w1 + 2.4 * Math.sin(u * Math.PI * 4 + i * 1.3 + k * 5); u ? ctx.lineTo(xx, yy) : ctx.moveTo(xx, yy); }
      ctx.stroke();
    }
  }
  shadowOn(1.5, 2.5, 0.2);
  for (const [yy, w] of tiers) { ctx.beginPath(); ctx.ellipse(0, yy, w, w * 0.2 + 1.5, 0, 0, TAU); ctx.fillStyle = B; ctx.fill(); }
  shadowOff();
  for (const [yy, w] of tiers) {
    ctx.beginPath(); ctx.ellipse(0, yy, w, w * 0.2 + 1.5, 0, 0, TAU); ctx.strokeStyle = ink(0.55); ctx.lineWidth = 0.8; ctx.stroke();
    ctx.beginPath(); ctx.ellipse(0, yy - 0.8, w * 0.84, w * 0.14 + 0.8, 0, Math.PI * 1.08, Math.PI * 1.92); ctx.strokeStyle = 'rgba(255,255,255,0.5)'; ctx.lineWidth = 1; ctx.stroke();
  }
  const cy = 124;
  if (glow > 0) {
    const g = ctx.createRadialGradient(0, cy, 1, 0, cy, 30);
    g.addColorStop(0, css(C.indigo, 0.6 * glow)); g.addColorStop(1, css(C.indigo, 0));
    ctx.fillStyle = g; ctx.fillRect(-30, cy - 30, 60, 60);
  }
  line(0, 112, 0, cy - 5, Bd, 1.4);
  fillRR(-8, cy - 5, 16, 10, 1.5, C.navy, ink(0.7), 0.8);
  for (const k of [-4, 0, 4]) circle(k, cy, 1.1, css(C.gold));
  ctx.restore();
}

// ------------------------------------------------------------- paper slips
// A slip of paper carrying a quotation or a headline, as it might be pinned to
// the survey. lines are [text, style] with style 'head' | 'quote' | 'mono' |
// 'note'. Returns the slip's size, so stamps can be placed on it.
function slipSize(lines, w) {
  let h = 16;
  for (const [, st] of lines) h += st === 'head' ? 15 : st === 'quote' ? 19 : st === 'gap' ? 6 : 14.5;
  return { w, h };
}
function slip(x, y, w, lines, o = {}) {
  const { angle = 0, alpha = 1, k = 1, strike = 0, tint = C.card, pin = true } = o;
  if (alpha <= 0 || k <= 0) return { w, h: 0 };
  const { h } = slipSize(lines, w);
  ctx.save(); ctx.translate(x, y - (1 - eout(clamp(k))) * 14); ctx.rotate(angle); ctx.globalAlpha *= alpha * clamp(k * 1.5);
  shadowOn(2, 3, 0.18); fillRR(-w / 2, 0, w, h, 2, tint); shadowOff();
  fillRR(-w / 2, 0, w, h, 2, null, ink(0.45), 0.9);
  let yy = 13;
  for (const [s, st, col] of lines) {
    if (st === 'gap') { yy += 6; continue; }
    if (st === 'head') { text(s, -w / 2 + 11, yy, `600 9.5px ${FONT.sans}`, col || ink(0.62), 'left', 'middle', 1.1); yy += 15; }
    else if (st === 'quote') { text(s, -w / 2 + 11, yy + 2, `15.5px ${FONT.serif}`, col || C.ink); yy += 19; }
    else if (st === 'mono') { text(s, -w / 2 + 11, yy, `11px ${FONT.mono}`, col || C.ink); yy += 14.5; }
    else { text(s, -w / 2 + 11, yy, `italic 12px ${FONT.serif}`, col || ink(0.72)); yy += 14.5; }
  }
  if (strike > 0) { ctx.save(); ctx.strokeStyle = css(C.vermilion, 0.85); ctx.lineWidth = 1.6; ctx.lineCap = 'round'; ctx.beginPath(); ctx.moveTo(-w / 2 + 9, h * 0.5 + 3); ctx.lineTo(-w / 2 + 9 + (w - 18) * clamp(strike), h * 0.5 - 2); ctx.stroke(); ctx.restore(); }
  if (pin) { circle(w / 2 - 12, 9, 3.2, C.vermilion, ink(0.5), 0.6); circle(w / 2 - 12.8, 8.2, 1, 'rgba(255,255,255,0.6)'); }
  ctx.restore();
  return { w, h };
}

// ------------------------------------------------------------ instruments
// A brass dial. value in [0, 1] sweeps the needle through 240 degrees.
function dial(x, y, r, value, o = {}) {
  const { ticks = 9, face = C.card, needle = C.vermilion, labels = [], title } = o;
  const a0 = Math.PI * 0.83, sweep = Math.PI * 1.34;
  shadowOn(2, 3, 0.2); circle(x, y, r + 5, C.brass); shadowOff();
  circle(x, y, r + 5, null, ink(0.55), 1); circle(x, y, r, face, ink(0.5), 0.9);
  for (let i = 0; i < ticks; i++) {
    const a = a0 + (sweep * i) / (ticks - 1), big = i % 2 === 0;
    line(x + Math.cos(a) * (r - (big ? 8 : 5)), y + Math.sin(a) * (r - (big ? 8 : 5)), x + Math.cos(a) * (r - 2), y + Math.sin(a) * (r - 2), ink(0.6), big ? 1.1 : 0.7);
  }
  for (const [v, s] of labels) { const a = a0 + sweep * v; text(s, x + Math.cos(a) * (r - 17), y + Math.sin(a) * (r - 17), `600 ${Math.max(7, r * 0.17)}px ${FONT.sans}`, ink(0.75), 'center'); }
  if (title) text(title, x, y + r * 0.52, `italic ${Math.max(8, r * 0.2)}px ${FONT.serif}`, ink(0.65), 'center');
  const a = a0 + sweep * clamp(value);
  ctx.save(); ctx.translate(x, y); ctx.rotate(a);
  ctx.fillStyle = needle; ctx.beginPath(); ctx.moveTo(-r * 0.16, -1.8); ctx.lineTo(r * 0.82, 0); ctx.lineTo(-r * 0.16, 1.8); ctx.closePath(); ctx.fill();
  ctx.restore();
  circle(x, y, 3.2, C.ink);
}
// A surveyor's flag planted at (x, y): a pole with a pennant and a line of text.
function pennant(x, y, h, color, o = {}) {
  const { k = 1, wave = 0, label, sub } = o;
  if (k <= 0) return;
  const hh = h * eout(clamp(k));
  line(x, y, x, y - hh, ink(0.75), px(1.3));
  circle(x, y - hh, px(1.6), C.ink);
  const w = h * 0.5, fy = y - hh + px(2);
  ctx.beginPath(); ctx.moveTo(x, fy);
  ctx.quadraticCurveTo(x + w * 0.5, fy + h * 0.06 + Math.sin(wave) * h * 0.03, x + w, fy + h * 0.12);
  ctx.quadraticCurveTo(x + w * 0.5, fy + h * 0.2 + Math.sin(wave + 1) * h * 0.03, x, fy + h * 0.26);
  ctx.closePath(); ctx.fillStyle = color; ctx.fill(); ctx.strokeStyle = ink(0.5); ctx.lineWidth = px(0.7); ctx.stroke();
  if (label) text(label, x + w + px(5), fy + h * 0.08, `600 ${fs(10.5, 9.5)}px ${FONT.sans}`, C.ink, 'left', 'middle', px(1));
  if (sub) text(sub, x + w + px(5), fy + h * 0.08 + fs(13, 11.5), `italic ${fs(11.5, 10.5)}px ${FONT.serif}`, ink(0.7), 'left');
}
function cloud(x, y, s, alpha = 1) {
  ctx.save(); ctx.globalAlpha *= alpha; ctx.translate(x, y); ctx.scale(s, s);
  ctx.fillStyle = '#FBF6EA'; ctx.strokeStyle = ink(0.22); ctx.lineWidth = 0.9 / s;
  ctx.beginPath(); ctx.moveTo(-34, 8); ctx.quadraticCurveTo(-46, 6, -40, -3); ctx.quadraticCurveTo(-36, -13, -22, -9);
  ctx.quadraticCurveTo(-16, -22, 0, -16); ctx.quadraticCurveTo(12, -24, 22, -11); ctx.quadraticCurveTo(40, -13, 40, 0);
  ctx.quadraticCurveTo(46, 7, 34, 8); ctx.closePath(); ctx.fill(); ctx.stroke();
  ctx.restore();
}
function bird(x, y, s, flap) {
  ctx.save(); ctx.translate(x, y); ctx.scale(s, s); ctx.strokeStyle = ink(0.6); ctx.lineWidth = 1 / s; ctx.lineCap = 'round';
  const u = 3 + 2.2 * Math.sin(flap);
  ctx.beginPath(); ctx.moveTo(-6, -u); ctx.quadraticCurveTo(-3, -u - 1.5, 0, 0); ctx.quadraticCurveTo(3, -u - 1.5, 6, -u); ctx.stroke();
  ctx.restore();
}
// The film's small mark: a cheque with its stub, as on the plates.
function chequeMark(x, y, w, h, alpha = 1) {
  if (alpha <= 0) return;
  ctx.save(); ctx.globalAlpha *= alpha;
  shadowOn(1.5, 2, 0.2); fillRR(x, y, w, h, 2, C.card); shadowOff();
  fillRR(x, y, w, h, 2, null, ink(0.55), 0.8);
  const st = w * 0.26;
  ctx.save(); ctx.setLineDash([2, 2]); line(x + st, y + 3, x + st, y + h - 3, ink(0.45), 0.8); ctx.restore();
  ctx.save(); ctx.strokeStyle = 'rgba(44,107,102,0.45)'; ctx.lineWidth = 0.6;
  for (let k = 0; k < 2; k++) { ctx.beginPath(); for (let u = x + st + 4; u <= x + w - 4; u += 1.5) { const v = y + h * 0.16 + k * 2 + 1.4 * Math.sin(u * 0.45 + k * 2); u === x + st + 4 ? ctx.moveTo(u, v) : ctx.lineTo(u, v); } ctx.stroke(); }
  ctx.restore();
  line(x + st + 6, y + h * 0.55, x + w - 20, y + h * 0.55, ink(0.28), 0.7);
  fillRR(x + w - 17, y + h * 0.36, 12, h * 0.2, 1, null, ink(0.4), 0.7);
  line(x + 4, y + h * 0.45, x + st - 4, y + h * 0.45, ink(0.25), 0.7);
  line(x + 4, y + h * 0.65, x + st - 4, y + h * 0.65, ink(0.25), 0.7);
  ctx.save(); ctx.strokeStyle = '#27406B'; ctx.lineWidth = 1; ctx.beginPath();
  const sx = x + st + 10, sy = y + h * 0.8;
  ctx.moveTo(sx, sy);
  ctx.bezierCurveTo(sx + 4, sy - 7, sx + 7, sy + 3, sx + 10, sy - 3);
  ctx.bezierCurveTo(sx + 13, sy - 8, sx + 15, sy + 4, sx + 19, sy - 1);
  ctx.bezierCurveTo(sx + 22, sy - 4, sx + 24, sy + 1, sx + 27, sy - 1);
  ctx.stroke(); ctx.restore();
  ctx.restore();
}

// ------------------------------------------------------- stones and coins
// A headstone with its foot at (x, y), for a lock that has died. Drawn in
// world units; k in [0, 1] raises it out of the ground.
function headstone(x, y, w, h, o = {}) {
  const { name = '', year = '', note = [], k = 1, color = '#D3CCBD', lean = 0, alpha = 1 } = o;
  if (k <= 0 || alpha <= 0) return;
  const shape = (d) => { ctx.beginPath(); ctx.moveTo(-w / 2 + d, 0); ctx.lineTo(-w / 2 + d, -h + w / 2); ctx.arc(0, -h + w / 2, w / 2 - d, Math.PI, 0); ctx.lineTo(w / 2 - d, 0); };
  ctx.save(); ctx.globalAlpha *= alpha; ctx.translate(x, y); ctx.rotate(lean); ctx.scale(1, Math.max(0.001, eback(clamp(k))));
  shadowOn(2, 2, 0.14); shape(0); ctx.closePath(); ctx.fillStyle = color; ctx.fill(); shadowOff();
  ctx.strokeStyle = ink(0.5); ctx.lineWidth = px(0.9); ctx.stroke();
  shape(3.5); ctx.strokeStyle = ink(0.16); ctx.lineWidth = px(0.7); ctx.stroke();
  const f = `600 ${fs(11, 9.5, 18)}px ${FONT.sans}`, sp = px(1.2), ty = -h + w * 0.46;
  text(name, sp / 2, ty, f, ink(0.82), 'center', 'middle', sp);
  text(year, 0, ty + fs(15, 13, 24), `italic ${fs(12.5, 11, 20)}px ${FONT.serif}`, ink(0.7), 'center');
  note.forEach((l, i) => text(l, 0, ty + fs(33, 28, 52) + i * fs(12.5, 11.5, 20), `italic ${fs(10.5, 9.5, 17)}px ${FONT.serif}`, ink(0.66), 'center'));
  ctx.restore();
  // grass at the foot
  ctx.strokeStyle = ink(0.32 * alpha); ctx.lineWidth = px(0.8); ctx.beginPath();
  for (const dx of [-w / 2 - 5, -w / 2 - 1, w / 2 + 2, w / 2 + 6]) { ctx.moveTo(x + dx, y); ctx.lineTo(x + dx - 1.5, y - 5); ctx.moveTo(x + dx + 2, y); ctx.lineTo(x + dx + 3, y - 4); }
  ctx.stroke();
}
// A coin seen face on, with its ticker. metal: 'gold' | 'silver' | 'copper'.
// gray drains it, as for a coin whose lock has failed.
function coin(x, y, r, ticker, o = {}) {
  const { metal = 'gold', alpha = 1, gray = 0 } = o;
  if (alpha <= 0) return;
  const col = mix({ gold: '#D2A544', silver: '#BCC1C6', copper: '#BC7E57' }[metal], '#A9A39A', gray * 0.8);
  ctx.save(); ctx.globalAlpha *= alpha;
  shadowOn(2, 3, 0.2); circle(x, y, r, css(col)); shadowOff();
  circle(x, y, r, null, ink(0.55), 1);
  ctx.strokeStyle = css(shade(col, 0.68)); ctx.lineWidth = 0.8; ctx.beginPath();
  const n = Math.max(24, Math.round(r * 1.7));
  for (let i = 0; i < n; i++) { const a = (i / n) * TAU; ctx.moveTo(x + Math.cos(a) * (r - 0.6), y + Math.sin(a) * (r - 0.6)); ctx.lineTo(x + Math.cos(a) * (r - 3.2), y + Math.sin(a) * (r - 3.2)); }
  ctx.stroke();
  circle(x, y, r - 4.6, null, css(shade(col, 0.7)), 1);
  ctx.beginPath(); ctx.arc(x, y, r - 7, Math.PI * 1.12, Math.PI * 1.5); ctx.strokeStyle = 'rgba(255,255,255,0.5)'; ctx.lineWidth = 1.4; ctx.lineCap = 'round'; ctx.stroke();
  text(ticker, x + 0.4, y + 0.6, `700 ${Math.max(7.5, r * (ticker.length > 3 ? 0.4 : 0.48))}px ${FONT.sans}`, css(shade(col, 0.4)), 'center', 'middle', 0.4);
  ctx.restore();
}
// A small framed card with a heading, for charts and tables laid over the scene.
// Returns nothing; fn draws the contents in the card's own coordinates.
function panel(x, y, w, h, title, k, fn, o = {}) {
  if (k <= 0) return;
  withLayer(clamp(k), () => {
    ctx.save(); ctx.translate(x, y - (1 - eout(clamp(k))) * 10);
    shadowOn(3, 3, 0.16); fillRR(0, 0, w, h, 3, o.fill || C.card); shadowOff();
    fillRR(0, 0, w, h, 3, null, ink(0.6), 1); fillRR(4, 4, w - 8, h - 8, 2, null, ink(0.2), 0.6);
    if (title) text(title, 15, 19, `600 10.5px ${FONT.sans}`, ink(0.72), 'left', 'middle', 1.6);
    if (o.note) text(o.note, w - 14, 19, `italic 12px ${FONT.serif}`, ink(0.62), 'right');
    fn();
    ctx.restore();
  });
}
